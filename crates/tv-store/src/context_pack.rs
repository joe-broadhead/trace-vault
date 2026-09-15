//! Deterministic Context Pack construction from sealed canonical evidence.
//!
//! See `tv_domain::context_pack` for the wire contract and
//! `docs/contracts/context-pack.v1.schema.json` for the frozen schema. This
//! module is read-only: it never mutates canonical or raw tables.

use crate::vault::{StoreError, Vault};
use rusqlite::{params, ToSql};
use serde_json::Value;
use tv_domain::context_pack::{
    event_role, extract_event_text, ContextPack, ContextPackSpec, Elision, ElisionKind, FileEffect,
    OriginSegment, PackOrigin, PackTurn, RedactionInfo, RepoRef, ToolRef, TurnRole, TurnTrust,
    WorkingState,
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

impl Vault {
    /// Build a bounded, deterministic, provenance-exact Context Pack.
    ///
    /// Returns a pack with an empty `origin.segments` when no selector matched;
    /// callers decide whether that is an error (the CLI exits 5).
    pub fn build_context_pack(&self, spec: &ContextPackSpec) -> Result<ContextPack, StoreError> {
        let sessions = self.resolve_context_sessions(spec)?;
        // Fixed-width timestamp: chrono's default `to_rfc3339()` prints a
        // variable number of fractional-second digits, so the serialized length
        // (and therefore `budget.token_estimate`, and therefore the
        // content-addressed `pack_id`) could differ between two builds of the
        // same evidence. Millisecond precision is fixed-width.
        let generated_at = now_utc().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        let mut turns: Vec<PackTurn> = Vec::new();
        let mut elided: Vec<Elision> = Vec::new();
        let mut tool_skipped: usize = 0;
        for s in &sessions {
            self.collect_session_turns(spec, s, &mut turns, &mut elided, &mut tool_skipped)?;
        }
        if tool_skipped > 0 {
            elided.push(Elision {
                kind: ElisionKind::ToolOutput,
                reason: "policy: tool output excluded (include_tool_output=false)".into(),
                dropped: Some(tool_skipped),
                range: None,
                event_id: None,
                truncated_bytes: None,
            });
        }

        let working = self.build_working_state(spec, &sessions)?;

        // --- Soft budget: keep the most recent contiguous suffix of turns. ---
        let budget_bytes = spec.budget_tokens.saturating_mul(4);
        let overhead = serialized_len(&self.assemble(
            spec,
            &generated_at,
            &sessions,
            &[],
            working.clone(),
            elided.clone(),
        )?)?;
        let allowance = budget_bytes.saturating_sub(overhead);
        let mut keep_from = turns.len();
        let mut acc = 0usize;
        for i in (0..turns.len()).rev() {
            let sz = turn_size(&turns[i]);
            if keep_from != turns.len() && acc.saturating_add(sz) > allowance {
                break;
            }
            acc = acc.saturating_add(sz);
            keep_from = i;
        }
        let kept: Vec<PackTurn> = if keep_from > 0 {
            elided.push(Elision {
                kind: ElisionKind::Turns,
                reason: "budget: oldest turns dropped".into(),
                dropped: Some(keep_from),
                range: Some([0, keep_from as i64 - 1]),
                event_id: None,
                truncated_bytes: None,
            });
            turns[keep_from..].to_vec()
        } else {
            turns
        };

        // --- Hard cap: trim optional content, then turns, to meet max_pack_bytes.
        // Origin + metadata are mandatory, so a pathological cap below that floor
        // cannot be met; every trim actually applied is recorded.
        let mut cap_working = working;
        let mut cap_turns = kept;
        let mut dropped_turns = 0usize;
        let mut dropped_working = false;
        loop {
            // Measure the pack with the elisions the current decisions *will*
            // produce, so a trim can never push the final pack back over the cap.
            let mut provisional = elided.clone();
            if dropped_working {
                provisional.push(Elision {
                    kind: ElisionKind::WorkingState,
                    reason: "hard max_pack_bytes: working_state dropped".into(),
                    dropped: None,
                    range: None,
                    event_id: None,
                    truncated_bytes: None,
                });
            }
            if dropped_turns > 0 {
                provisional.push(Elision {
                    kind: ElisionKind::Turns,
                    reason: "hard max_pack_bytes: oldest turns dropped".into(),
                    dropped: Some(dropped_turns),
                    range: None,
                    event_id: None,
                    truncated_bytes: None,
                });
            }
            let candidate = self.assemble(
                spec,
                &generated_at,
                &sessions,
                &cap_turns,
                cap_working.clone(),
                provisional.clone(),
            )?;
            if sealed_len(&candidate)? <= spec.max_pack_bytes {
                elided = provisional;
                break;
            }
            if cap_working.is_some() && !dropped_working {
                cap_working = None;
                dropped_working = true;
                continue;
            }
            if !cap_turns.is_empty() {
                cap_turns.remove(0);
                dropped_turns += 1;
                continue;
            }
            // Floor: mandatory origin/metadata alone exceed the cap.
            elided = provisional;
            break;
        }
        let mut pack = self.assemble(
            spec,
            &generated_at,
            &sessions,
            &cap_turns,
            cap_working,
            elided,
        )?;
        pack.seal()
            .map_err(|e| StoreError::Invalid(format!("context pack seal: {e}")))?;
        Ok(pack)
    }

    /// Build (but do not seal) a pack from already-composed pieces.
    fn assemble(
        &self,
        spec: &ContextPackSpec,
        generated_at: &str,
        sessions: &[SessionRow],
        turns: &[PackTurn],
        working: Option<WorkingState>,
        elided: Vec<Elision>,
    ) -> Result<ContextPack, StoreError> {
        let mut pack = ContextPack::new_empty(generated_at.to_string());
        pack.logical_session_id = spec.logical_session_id.clone();
        pack.redaction = RedactionInfo {
            applied: spec.redaction.applied(),
            policy: spec.redaction.as_policy_str().to_string(),
        };
        pack.origin = PackOrigin {
            segments: sessions
                .iter()
                .map(|s| OriginSegment {
                    harness: s.provider.clone(),
                    native_session_id: s.native_session_id.clone(),
                    vault_session_id: s.id.clone(),
                    logical_session_id: logical_from_metadata(&s.metadata_json),
                    first_at: s.started_at.clone(),
                    last_at: s.ended_at.clone(),
                    genesis_raw_record_id: s.raw_record_id.clone(),
                })
                .collect(),
        };
        pack.turns = turns.to_vec();
        pack.working_state = working;
        pack.budget.elided = elided;
        pack.budget.token_estimate = 0;
        let len = serialized_len(&pack)?;
        pack.budget.token_estimate = len.div_ceil(4);
        Ok(pack)
    }

    fn resolve_context_sessions(
        &self,
        spec: &ContextPackSpec,
    ) -> Result<Vec<SessionRow>, StoreError> {
        let mut out: Vec<SessionRow> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

        for sid in &spec.session_ids {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM sessions WHERE id=?1 OR native_session_id=?1"
            );
            if let Some(row) = self.fetch_session(&sql, &[sid as &dyn ToSql])? {
                if seen.insert(row.id.clone()) {
                    out.push(row);
                }
            }
        }
        for n in &spec.native_sessions {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM sessions WHERE provider=?1 AND native_session_id=?2"
            );
            if let Some(row) = self.fetch_session(&sql, &[&n.provider, &n.native_session_id])? {
                if seen.insert(row.id.clone()) {
                    out.push(row);
                }
            }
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
            let rows = stmt.query_map(params![ls], |r| {
                Ok(SessionRow {
                    id: r.get(0)?,
                    provider: r.get(1)?,
                    native_session_id: r.get(2)?,
                    started_at: r.get(3)?,
                    ended_at: r.get(4)?,
                    metadata_json: r.get(5)?,
                    raw_record_id: r.get(6)?,
                })
            })?;
            for row in rows {
                let row = row?;
                if seen.insert(row.id.clone()) {
                    out.push(row);
                }
            }
        }

        // Preserve the caller's explicit selector order when one was given: the
        // first `--session`/`--native-session` is the primary origin (the segment
        // being handed off from), and the marker names `origin.segments.first()`.
        // Re-sorting here would let a content-hash id tiebreak pick an arbitrary
        // sibling instead (observed live on the Telegram chain). Only sort when
        // selection was by the logical id alone, to stay deterministic.
        if !has_explicit_selector {
            out.sort_by(|a, b| {
                a.started_at
                    .cmp(&b.started_at)
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
        Ok(out)
    }

    fn fetch_session(
        &self,
        sql: &str,
        params: &[&dyn ToSql],
    ) -> Result<Option<SessionRow>, StoreError> {
        let mut stmt = self.conn().prepare(sql)?;
        let mut rows = stmt.query(params)?;
        match rows.next()? {
            Some(r) => Ok(Some(SessionRow {
                id: r.get(0)?,
                provider: r.get(1)?,
                native_session_id: r.get(2)?,
                started_at: r.get(3)?,
                ended_at: r.get(4)?,
                metadata_json: r.get(5)?,
                raw_record_id: r.get(6)?,
            })),
            None => Ok(None),
        }
    }

    fn collect_session_turns(
        &self,
        spec: &ContextPackSpec,
        s: &SessionRow,
        turns: &mut Vec<PackTurn>,
        elided: &mut Vec<Elision>,
        tool_skipped: &mut usize,
    ) -> Result<(), StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT e.id, e.event_type, e.native_type, e.occurred_at, e.payload_json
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
        let rows = stmt.query_map(params![s.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;

        for row in rows {
            let (eid, etype, native, occurred, payload_s) = row?;
            let payload: Value = serde_json::from_str(&payload_s).unwrap_or(Value::Null);
            let Some(role) = event_role(&etype, &native, &payload) else {
                continue;
            };
            let trust = match role {
                TurnRole::User => TurnTrust::User,
                TurnRole::Assistant => TurnTrust::Model,
                TurnRole::Tool => {
                    if !spec.include_tool_output {
                        *tool_skipped += 1;
                        continue;
                    }
                    TurnTrust::UntrustedToolOutput
                }
                TurnRole::System => continue,
            };
            let Some(text) = extract_event_text(&payload) else {
                continue;
            };
            let mut text = if spec.redaction.applied() {
                crate::derive::redact_text(&text)
            } else {
                text
            };
            if text.trim().is_empty() {
                continue;
            }
            let mut truncated = false;
            if text.len() > MAX_TURN_BYTES {
                let original = text.len();
                truncate_utf8(&mut text, MAX_TURN_BYTES);
                truncated = true;
                elided.push(Elision {
                    kind: ElisionKind::Turns,
                    reason: "turn truncated to max bytes".into(),
                    dropped: None,
                    range: None,
                    event_id: Some(eid.clone()),
                    truncated_bytes: Some(original),
                });
            }
            turns.push(PackTurn {
                role,
                text,
                at: occurred,
                source_event_id: Some(eid),
                trust,
                truncated: truncated.then_some(true),
            });
        }
        Ok(())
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
            if spec.include_file_effects {
                let mut stmt = self.conn().prepare(
                    "SELECT path, effect_type, event_id FROM file_effects
                     WHERE session_id=?1 ORDER BY rowid DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![s.id, MAX_FILES as i64], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })?;
                for row in rows {
                    let (path, effect, event_id) = row?;
                    let path = redact_opt(spec, &path);
                    if seen_files.insert((path.clone(), effect.clone())) {
                        files.push(FileEffect {
                            path,
                            effect,
                            event_id,
                        });
                    }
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

fn serialized_len(pack: &ContextPack) -> Result<usize, StoreError> {
    serde_json::to_vec(pack)
        .map(|b| b.len())
        .map_err(|e| StoreError::Invalid(format!("context pack serialize: {e}")))
}

/// Size of the pack as it will actually ship (sealed). Used for the hard cap so
/// `pack_id`/`integrity` bytes are accounted for.
fn sealed_len(pack: &ContextPack) -> Result<usize, StoreError> {
    let mut sealed = pack.clone();
    sealed
        .seal()
        .map_err(|e| StoreError::Invalid(format!("context pack seal: {e}")))?;
    serialized_len(&sealed)
}

fn turn_size(turn: &PackTurn) -> usize {
    serde_json::to_vec(turn).map(|b| b.len()).unwrap_or(0) + 1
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

fn redact_opt(spec: &ContextPackSpec, s: &str) -> String {
    if spec.redaction.applied() {
        crate::derive::redact_text(s)
    } else {
        s.to_string()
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
