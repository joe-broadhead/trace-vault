//! Deterministic Context Pack construction from sealed canonical evidence.
//!
//! See `tv_domain::context_pack` for the wire contract and
//! `docs/contracts/context-pack.v1.schema.json` for the schema (additive within v1). This
//! module is read-only: it never mutates canonical or raw tables. Event
//! payloads are read only through `Vault::pack_session_events`.
//!
//! Composition:
//! 1. Resolve selectors to origin segments; a selector that resolves to
//!    nothing is an `origin` elision. `origin.segments[0]` is the primary.
//! 2. Collect each segment's turns. `turns` lists the lowest-priority segment
//!    first and the primary last, each oldest first, so every budget trim
//!    (which drops from the front) spends older siblings before the primary.
//! 3. Soft budget (`budget_tokens`): drop the fewest oldest turns that fit,
//!    keeping at least one.
//! 4. Hard cap (`max_pack_bytes`): drop `working_state`, then more turns.
//!
//! Every size is the exact compact serialization of the sealed pack, and
//! `budget.token_estimate` is that size divided by 4, rounded up.

use crate::redact::{redact, RedactionLevel};
use crate::vault::{StoreError, Vault};
use rusqlite::{params, ToSql};
use serde_json::Value;
use tv_domain::context_pack::{
    event_role, extract_event_text, is_harness_injected, ContextPack, ContextPackSpec, Elision,
    ElisionKind, FileEffect, OriginSegment, PackOrigin, PackRedaction, PackTurn, RedactionInfo,
    RepoRef, ToolRef, TurnRole, TurnTrust, WorkingState,
};
use tv_domain::time::now_utc;

/// Per-turn hard cap before budget composition (bytes).
const MAX_TURN_BYTES: usize = 4 * 1024;
/// Bound on working-state collections.
const MAX_FILES: usize = 50;
const MAX_TOOLS: usize = 50;
const MAX_REPOS: usize = 10;

/// The `sessions` row shape the pack builder needs.
#[derive(Clone, Debug)]
struct SessionRow {
    id: String,
    provider: String,
    native_session_id: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
    metadata_json: String,
    raw_record_id: String,
}

const SESSION_COLUMNS: &str =
    "id, provider, native_session_id, started_at, ended_at, metadata_json, raw_record_id";

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: row.get(0)?,
        provider: row.get(1)?,
        native_session_id: row.get(2)?,
        started_at: row.get(3)?,
        ended_at: row.get(4)?,
        metadata_json: row.get(5)?,
        raw_record_id: row.get(6)?,
    })
}

/// One canonical event of a session, as the pack builder reads it.
pub(crate) struct PackEvent {
    pub(crate) id: String,
    pub(crate) event_type: String,
    pub(crate) native_type: String,
    pub(crate) occurred_at: Option<String>,
    pub(crate) payload_json: String,
}

/// A turn before budgeting, with the truncation record it brings along. The
/// record is emitted only if the turn is kept.
struct Candidate {
    turn: PackTurn,
    truncation: Option<Elision>,
}

/// What the budget passes decided. Turns `[soft_drop + hard_drop..]` are kept.
#[derive(Clone, Copy)]
struct Trim {
    soft_drop: usize,
    hard_drop: usize,
    working_dropped: bool,
}

/// Everything fixed before budgeting.
struct Draft<'a> {
    spec: &'a ContextPackSpec,
    generated_at: String,
    sessions: Vec<SessionRow>,
    /// Origin, tool-output and working-state policy elisions.
    policy: Vec<Elision>,
    candidates: Vec<Candidate>,
    working: Option<WorkingState>,
}

impl Vault {
    /// Build a bounded, deterministic, provenance-exact Context Pack.
    ///
    /// Returns a pack with an empty `origin.segments` when no selector matched;
    /// callers decide whether that is an error (the CLI exits 5).
    pub fn build_context_pack(&self, spec: &ContextPackSpec) -> Result<ContextPack, StoreError> {
        let (sessions, mut policy) = self.resolve_context_sessions(spec)?;
        // Fixed-width timestamp: chrono's default `to_rfc3339()` prints a
        // variable number of fractional-second digits, so the serialized length
        // (and therefore `budget.token_estimate`, and therefore the
        // content-addressed `pack_id`) could differ between two builds of the
        // same evidence. Millisecond precision is fixed-width.
        let generated_at = now_utc().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        let mut tool_skipped = 0usize;
        let mut segments = Vec::with_capacity(sessions.len());
        for s in &sessions {
            segments.push(self.collect_session_turns(spec, s, &mut tool_skipped)?);
        }
        if tool_skipped > 0 {
            policy.push(Elision {
                dropped: Some(tool_skipped),
                ..Elision::new(
                    ElisionKind::ToolOutput,
                    "policy: tool output excluded (include_tool_output=false)",
                )
            });
        }
        // Lowest priority first, primary last: see the module docs.
        let candidates: Vec<Candidate> = segments.into_iter().rev().flatten().collect();

        let working = if spec.include_file_effects {
            self.build_working_state(spec, &sessions)?
        } else {
            if !sessions.is_empty() {
                policy.push(Elision::new(
                    ElisionKind::WorkingState,
                    "policy: working_state excluded (include_file_effects=false)",
                ));
            }
            None
        };

        let draft = Draft {
            spec,
            generated_at,
            sessions,
            policy,
            candidates,
            working,
        };
        let n = draft.candidates.len();

        // Soft budget: the fewest oldest turns dropped that fit, keeping one.
        let budget_bytes = spec.budget_tokens.saturating_mul(4);
        let mut trim = Trim {
            soft_drop: 0,
            hard_drop: 0,
            working_dropped: false,
        };
        trim.soft_drop = draft.fewest_drops(budget_bytes, n.saturating_sub(1), |k| Trim {
            soft_drop: k,
            ..trim
        })?;

        // Hard cap: working_state first, then turns down to none. Origin and
        // metadata are mandatory, so a cap below that floor cannot be met;
        // the pack then holds no optional content and records every trim.
        if draft.size(trim)? > spec.max_pack_bytes && draft.working.is_some() {
            trim.working_dropped = true;
        }
        trim.hard_drop = draft.fewest_drops(spec.max_pack_bytes, n - trim.soft_drop, |k| Trim {
            hard_drop: k,
            ..trim
        })?;

        let mut pack = draft.assemble(trim)?;
        pack.seal()
            .map_err(|e| StoreError::Invalid(format!("context pack seal: {e}")))?;
        Ok(pack)
    }

    /// Resolve the spec's selectors, primary first. A selector that matches
    /// no session is returned as an `origin` elision, never dropped silently.
    fn resolve_context_sessions(
        &self,
        spec: &ContextPackSpec,
    ) -> Result<(Vec<SessionRow>, Vec<Elision>), StoreError> {
        let mut out: Vec<SessionRow> = Vec::new();
        let mut unresolved: Vec<Elision> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut keep =
            |row: Option<SessionRow>, selector: String, out: &mut Vec<SessionRow>| match row {
                Some(row) => {
                    if seen.insert(row.id.clone()) {
                        out.push(row);
                    }
                }
                None => unresolved.push(origin_unresolved(selector)),
            };

        for sid in &spec.session_ids {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM sessions WHERE id=?1 OR native_session_id=?1
                 ORDER BY id != ?1, id LIMIT 1"
            );
            let row = self.fetch_session(&sql, &[sid as &dyn ToSql])?;
            keep(row, format!("session:{sid}"), &mut out);
        }
        for n in &spec.native_sessions {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM sessions WHERE provider=?1 AND native_session_id=?2
                 ORDER BY id LIMIT 1"
            );
            let row = self.fetch_session(&sql, &[&n.provider, &n.native_session_id])?;
            keep(
                row,
                format!("native-session:{}:{}", n.provider, n.native_session_id),
                &mut out,
            );
        }
        // `--logical-session` is the identity recorded on the pack. It only
        // *selects* sessions when no explicit selector was given; otherwise it
        // is record-only, so `--session`/`--native-session` alone determine the
        // origin (and thus the marker's `origin=`) rather than every session
        // sharing the logical id. Without this, a handoff given both a
        // `--from` origin and a logical id produced a marker whose origin could
        // be an arbitrary sibling segment.
        let has_explicit_selector =
            !spec.session_ids.is_empty() || !spec.native_sessions.is_empty();
        if let Some(ls) = spec
            .logical_session_id
            .as_ref()
            .filter(|_| !has_explicit_selector)
        {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM sessions \
                 WHERE json_extract(metadata_json, '$.logical_session_id')=?1"
            );
            let mut stmt = self.conn().prepare(&sql)?;
            let rows = stmt.query_map(params![ls], row_to_session)?;
            let before = out.len();
            for row in rows {
                let row = row?;
                if seen.insert(row.id.clone()) {
                    out.push(row);
                }
            }
            if out.len() == before {
                unresolved.push(origin_unresolved(format!("logical-session:{ls}")));
            }
            // No caller order to keep: the most recently active segment is the
            // primary (the one being continued), then older ones; the id breaks
            // ties and undated segments sort last, so the order is
            // deterministic.
            out.sort_by(|a, b| {
                let last = |s: &SessionRow| s.ended_at.clone().or_else(|| s.started_at.clone());
                match (last(a), last(b)) {
                    (Some(x), Some(y)) => y.cmp(&x),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                }
                .then_with(|| a.id.cmp(&b.id))
            });
        }
        // With explicit selectors the caller's order is kept: the first
        // `--session`/`--native-session` is the primary origin (the segment
        // being handed off from), and the marker names `origin.segments[0]`.
        // Re-sorting would let a content-hash id tiebreak pick an arbitrary
        // sibling instead (observed live on the Telegram chain).
        Ok((out, unresolved))
    }

    fn fetch_session(
        &self,
        sql: &str,
        params: &[&dyn ToSql],
    ) -> Result<Option<SessionRow>, StoreError> {
        let mut stmt = self.conn().prepare(sql)?;
        let mut rows = stmt.query(params)?;
        match rows.next()? {
            Some(r) => Ok(Some(row_to_session(r)?)),
            None => Ok(None),
        }
    }

    /// A session's live canonical events in order: tombstoned, excluded and
    /// redacted records are skipped. The only read of event payloads for
    /// packs.
    pub(crate) fn pack_session_events(
        &self,
        session_id: &str,
    ) -> Result<Vec<PackEvent>, StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT e.id, e.event_type, e.native_type, e.occurred_at, e.payload_json,
                    e.payload_sealed, e.content_hash_hex
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE e.session_id = ?1
               AND r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND NOT EXISTS (
                 SELECT 1 FROM tombstones t
                 WHERE (t.entity_kind='raw_record' AND t.entity_id=r.id)
               )
             ORDER BY COALESCE(e.sequence, 0), e.id",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            Ok((
                PackEvent {
                    id: r.get(0)?,
                    event_type: r.get(1)?,
                    native_type: r.get(2)?,
                    occurred_at: r.get(3)?,
                    payload_json: r.get(4)?,
                },
                r.get::<_, i64>(5)? != 0,
                r.get::<_, String>(6)?,
            ))
        })?;
        let rows = rows.collect::<Result<Vec<_>, _>>()?;
        // A sealed payload opens through the vault key (ADR 0012).
        rows.into_iter()
            .map(|(mut ev, sealed, hash)| {
                if sealed {
                    ev.payload_json = self.open_sealed(&ev.payload_json, &hash)?;
                }
                Ok(ev)
            })
            .collect()
    }

    fn collect_session_turns(
        &self,
        spec: &ContextPackSpec,
        s: &SessionRow,
        tool_skipped: &mut usize,
    ) -> Result<Vec<Candidate>, StoreError> {
        let mut out = Vec::new();
        for ev in self.pack_session_events(&s.id)? {
            let payload: Value = serde_json::from_str(&ev.payload_json).unwrap_or(Value::Null);
            let Some(role) = event_role(&ev.event_type, &ev.native_type, &payload) else {
                continue;
            };
            if role == TurnRole::System {
                continue;
            }
            if role == TurnRole::Tool && !spec.include_tool_output {
                *tool_skipped += 1;
                continue;
            }
            let Some(raw_text) = extract_event_text(&payload) else {
                continue;
            };
            let trust = match role {
                TurnRole::User if is_harness_injected(&payload, &raw_text) => {
                    TurnTrust::HarnessInjected
                }
                TurnRole::User => TurnTrust::User,
                TurnRole::Assistant => TurnTrust::Model,
                TurnRole::Tool | TurnRole::System => TurnTrust::UntrustedToolOutput,
            };
            let mut text = redact_opt(spec, &raw_text);
            if text.trim().is_empty() {
                continue;
            }
            let mut truncation = None;
            if text.len() > MAX_TURN_BYTES {
                let original = text.len();
                truncate_utf8(&mut text, MAX_TURN_BYTES);
                truncation = Some(Elision {
                    event_id: Some(ev.id.clone()),
                    truncated_bytes: Some(original),
                    ..Elision::new(ElisionKind::Turns, "turn truncated to max bytes")
                });
            }
            out.push(Candidate {
                turn: PackTurn {
                    role,
                    text,
                    at: pack_time(ev.occurred_at),
                    source_event_id: Some(ev.id),
                    trust,
                    truncated: truncation.is_some().then_some(true),
                },
                truncation,
            });
        }
        Ok(out)
    }

    fn build_working_state(
        &self,
        spec: &ContextPackSpec,
        sessions: &[SessionRow],
    ) -> Result<Option<WorkingState>, StoreError> {
        if sessions.is_empty() {
            return Ok(None);
        }
        let mut files: Vec<FileEffect> = Vec::new();
        let mut tools: Vec<ToolRef> = Vec::new();
        let mut repos: Vec<RepoRef> = Vec::new();
        let mut seen_files: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut seen_tools: std::collections::HashSet<(String, String, Option<String>)> =
            std::collections::HashSet::new();
        let mut seen_repos: std::collections::HashSet<(
            Option<String>,
            Option<String>,
            Option<String>,
        )> = std::collections::HashSet::new();

        for s in sessions {
            // Read canonical events for this session, not the global derived
            // `file_effects` table: a pack's working state is then fresh
            // without a full derived rebuild (which scans every event).
            for (event_id, path, effect) in self.file_effects_for_session(&s.id, MAX_FILES)? {
                let path = redact_opt(spec, &path);
                if seen_files.insert((path.clone(), effect.clone())) {
                    files.push(FileEffect {
                        path,
                        effect,
                        event_id,
                    });
                }
            }

            let mut stmt = self.conn().prepare(
                "SELECT tool_name, status FROM tool_executions
                 WHERE session_id=?1 ORDER BY rowid DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![s.id, MAX_TOOLS as i64], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (name, status) = row?;
                let name = name.unwrap_or_else(|| "unknown".into());
                if seen_tools.insert((name.clone(), status.clone(), None)) {
                    tools.push(ToolRef {
                        name,
                        status,
                        summary: None,
                    });
                }
            }

            if let Some(cwd) = session_cwd(&s.metadata_json) {
                let mut stmt = self.conn().prepare(
                    "SELECT r.canonical_remote, rl.branch, rl.commit_hash
                     FROM repository_locations rl
                     JOIN repositories r ON r.id = rl.repository_id
                     WHERE rl.local_path = ?1
                     ORDER BY r.id
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![cwd, MAX_REPOS as i64], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })?;
                for row in rows {
                    let (remote, branch, commit) = row?;
                    // A row with no remote, branch or commit says nothing; it
                    // would only spend budget as `{}`.
                    if remote.is_none() && branch.is_none() && commit.is_none() {
                        continue;
                    }
                    let remote = remote.map(|x| redact_opt(spec, &x));
                    if seen_repos.insert((remote.clone(), branch.clone(), commit.clone())) {
                        repos.push(RepoRef {
                            remote,
                            branch,
                            commit,
                        });
                    }
                }
            }
        }

        // Deterministic order independent of query plan/row order: a Context
        // Pack's `pack_id` is content-addressed, so every collection must have
        // a stable order or two builds of the same evidence could differ.
        files.sort_by(|a, b| {
            (a.path.as_str(), a.effect.as_str()).cmp(&(b.path.as_str(), b.effect.as_str()))
        });
        tools.sort_by(|a, b| {
            (a.name.as_str(), a.status.as_str()).cmp(&(b.name.as_str(), b.status.as_str()))
        });
        repos.sort_by(|a, b| {
            (
                a.remote.as_deref(),
                a.branch.as_deref(),
                a.commit.as_deref(),
            )
                .cmp(&(
                    b.remote.as_deref(),
                    b.branch.as_deref(),
                    b.commit.as_deref(),
                ))
        });

        files.truncate(MAX_FILES);
        tools.truncate(MAX_TOOLS);
        repos.truncate(MAX_REPOS);

        if files.is_empty() && tools.is_empty() && repos.is_empty() {
            return Ok(None);
        }
        Ok(Some(WorkingState {
            files,
            repositories: repos,
            tools,
            open_todos: Vec::new(),
        }))
    }
}

impl Draft<'_> {
    /// Smallest `k` in `0..=max_k` whose pack fits `limit`, or `max_k` when
    /// none does. `trim_with(k)` is the trim with `k` turns dropped by the
    /// pass being fitted.
    ///
    /// The size falls strictly as `k` grows from 1 (each turn is far larger
    /// than the digits its elision record gains), so a binary search over
    /// `1..=max_k` is exact. `k = 0` is tested on its own: it carries no
    /// elision record and can be smaller than `k = 1`.
    fn fewest_drops(
        &self,
        limit: usize,
        max_k: usize,
        trim_with: impl Fn(usize) -> Trim,
    ) -> Result<usize, StoreError> {
        if max_k == 0 || self.size(trim_with(0))? <= limit {
            return Ok(0);
        }
        let (mut lo, mut hi) = (1, max_k);
        if self.size(trim_with(hi))? > limit {
            return Ok(hi);
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.size(trim_with(mid))? <= limit {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        Ok(lo)
    }

    /// Exact size in bytes of the sealed pack for `trim`.
    fn size(&self, trim: Trim) -> Result<usize, StoreError> {
        serialized_len(&self.assemble(trim)?)
    }

    /// The unsealed pack for `trim`, with an exact `token_estimate`.
    fn assemble(&self, trim: Trim) -> Result<ContextPack, StoreError> {
        let first_kept = trim.soft_drop + trim.hard_drop;
        let kept = &self.candidates[first_kept..];

        let mut elided = self.policy.clone();
        elided.extend(kept.iter().filter_map(|c| c.truncation.clone()));
        if trim.soft_drop > 0 {
            elided.push(Elision {
                dropped: Some(trim.soft_drop),
                range: Some([0, trim.soft_drop as i64 - 1]),
                ..Elision::new(ElisionKind::Turns, "budget: oldest turns dropped")
            });
        }
        if trim.working_dropped {
            elided.push(Elision::new(
                ElisionKind::WorkingState,
                "hard max_pack_bytes: working_state dropped",
            ));
        }
        if trim.hard_drop > 0 {
            elided.push(Elision {
                dropped: Some(trim.hard_drop),
                range: Some([trim.soft_drop as i64, first_kept as i64 - 1]),
                ..Elision::new(
                    ElisionKind::Turns,
                    "hard max_pack_bytes: oldest turns dropped",
                )
            });
        }

        let mut pack = ContextPack::new_empty(self.generated_at.clone());
        pack.logical_session_id = self.spec.logical_session_id.clone();
        pack.redaction = RedactionInfo {
            applied: self.spec.redaction.applied(),
            policy: self.spec.redaction.as_policy_str().to_string(),
        };
        pack.origin = PackOrigin {
            segments: self
                .sessions
                .iter()
                .map(|s| OriginSegment {
                    harness: s.provider.clone(),
                    native_session_id: s.native_session_id.clone(),
                    vault_session_id: s.id.clone(),
                    logical_session_id: logical_from_metadata(&s.metadata_json),
                    first_at: pack_time(s.started_at.clone()),
                    last_at: pack_time(s.ended_at.clone()),
                    genesis_raw_record_id: s.raw_record_id.clone(),
                })
                .collect(),
        };
        pack.turns = kept.iter().map(|c| c.turn.clone()).collect();
        pack.working_state = if trim.working_dropped {
            None
        } else {
            self.working.clone()
        };
        pack.budget.elided = elided;
        // `pack_id` and `integrity.hex` have fixed widths, so placeholders
        // measure the sealed size exactly; `seal` overwrites them.
        pack.pack_id = format!("cp_{}", "0".repeat(32));
        pack.integrity.hex = "0".repeat(64);
        set_exact_token_estimate(&mut pack)?;
        Ok(pack)
    }
}

fn origin_unresolved(selector: String) -> Elision {
    Elision {
        dropped: Some(1),
        reason: format!("origin selector {selector} matched no ingested session"),
        selector: Some(selector),
        ..Elision::new(ElisionKind::Origin, "")
    }
}

/// `token_estimate = ceil(len / 4)`, where `len` includes the estimate's own
/// digits. Converges in at most two steps: the estimate only grows, and one
/// more digit adds one byte.
fn set_exact_token_estimate(pack: &mut ContextPack) -> Result<(), StoreError> {
    pack.budget.token_estimate = 0;
    for _ in 0..4 {
        let est = serialized_len(pack)?.div_ceil(4);
        if est == pack.budget.token_estimate {
            return Ok(());
        }
        pack.budget.token_estimate = est;
    }
    Ok(())
}

/// Timestamps as the schema promises them (RFC 3339). Native stores differ:
/// dsh records epoch milliseconds. RFC 3339 passes through unchanged; an
/// all-digit value is epoch seconds (10 digits or fewer) or milliseconds;
/// anything else is left out rather than guessed.
fn pack_time(at: Option<String>) -> Option<String> {
    let at = at?;
    if at.contains('T') && chrono::DateTime::parse_from_rfc3339(&at).is_ok() {
        return Some(at);
    }
    if at.is_empty() || at.len() > 16 || !at.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = at.parse().ok()?;
    let ms = if at.len() <= 10 {
        n.checked_mul(1000)?
    } else {
        n
    };
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

fn serialized_len(pack: &ContextPack) -> Result<usize, StoreError> {
    serde_json::to_vec(pack)
        .map(|b| b.len())
        .map_err(|e| StoreError::Invalid(format!("context pack serialize: {e}")))
}

fn truncate_utf8(s: &mut String, max: usize) {
    if s.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
}

/// Redact pack text at the spec's level. Never truncates: the per-turn cap
/// runs afterwards and records the size it cut from.
fn redact_opt(spec: &ContextPackSpec, s: &str) -> String {
    match spec.redaction {
        PackRedaction::Default => redact(s, RedactionLevel::Default),
        PackRedaction::Strict => redact(s, RedactionLevel::Strict),
        PackRedaction::None => s.to_string(),
    }
}

fn logical_from_metadata(metadata_json: &str) -> Option<String> {
    serde_json::from_str::<Value>(metadata_json)
        .ok()
        .and_then(|v| {
            v.get("logical_session_id")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
}

fn session_cwd(metadata_json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(metadata_json).ok()?;
    v.get("cwd")
        .or_else(|| v.get("directory"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::pack_time;

    #[test]
    fn pack_times_are_rfc3339_or_absent() {
        let t = |s: &str| pack_time(Some(s.to_string()));
        assert_eq!(
            t("2026-07-01T12:00:00.000Z").as_deref(),
            Some("2026-07-01T12:00:00.000Z")
        );
        assert_eq!(
            t("2026-07-01T14:00:00+02:00").as_deref(),
            Some("2026-07-01T14:00:00+02:00")
        );
        assert_eq!(
            t("1710000000000").as_deref(),
            Some("2024-03-09T16:00:00.000Z")
        );
        assert_eq!(t("1710000000").as_deref(), Some("2024-03-09T16:00:00.000Z"));
        assert_eq!(t("yesterday"), None);
        assert_eq!(t(""), None);
        assert_eq!(pack_time(None), None);
    }
}
