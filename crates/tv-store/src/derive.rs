//! Deterministic derivation of turns, usage, branches, correlations, search docs.

use crate::vault::Vault;
use rusqlite::params;
use serde_json::{json, Value};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::time::now_utc;
use uuid::Uuid;

pub const DERIVATION_VERSION: &str = "m3-derive-0.1.0";

#[derive(Debug, serde::Serialize, Default)]
pub struct DeriveStats {
    pub turns: u64,
    pub branches: u64,
    pub correlations: u64,
    pub usage_records: u64,
    pub search_docs: u64,
    pub file_effects: u64,
    pub repositories: u64,
}

impl Vault {
    /// Rebuild all derived projections from immutable raw/canonical tables.
    pub fn rebuild_derived(&self) -> Result<DeriveStats, crate::vault::StoreError> {
        let run_id = Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO derivation_runs(id, kind, version, started_at, finished_at, status, stats_json, error)
             VALUES (?1, 'full', ?2, ?3, NULL, 'running', '{}', NULL)",
            params![run_id, DERIVATION_VERSION, now_utc().to_rfc3339()],
        )?;

        let result: Result<DeriveStats, crate::vault::StoreError> = (|| {
            self.clear_derived()?;
            let stats = DeriveStats {
                turns: self.derive_turns()?,
                branches: self.derive_branches()?,
                correlations: self.derive_correlations()?,
                usage_records: self.derive_usage()?,
                file_effects: self.derive_file_effects()?,
                repositories: self.derive_repositories()?,
                search_docs: self.rebuild_search_index()?,
            };
            Ok(stats)
        })();

        match result {
            Ok(s) => {
                self.conn().execute(
                    "UPDATE derivation_runs SET finished_at=?1, status='completed', stats_json=?2 WHERE id=?3",
                    params![
                        now_utc().to_rfc3339(),
                        serde_json::to_string(&s).unwrap(),
                        run_id
                    ],
                )?;
                Ok(s)
            }
            Err(e) => {
                let msg = e.to_string();
                let _ = self.conn().execute(
                    "UPDATE derivation_runs SET finished_at=?1, status='failed', error=?2 WHERE id=?3",
                    params![now_utc().to_rfc3339(), msg, run_id],
                );
                Err(e)
            }
        }
    }

    fn clear_derived(&self) -> Result<(), crate::vault::StoreError> {
        let c = self.conn();
        for t in [
            "turns",
            "branches",
            "correlations",
            "usage_records",
            "file_effects",
            "repository_locations",
            "repositories",
            "search_docs",
        ] {
            c.execute(&format!("DELETE FROM {t}"), [])?;
        }
        // FTS rebuild
        c.execute("DELETE FROM search_fts", []).ok();
        Ok(())
    }

    fn derive_turns(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, session_id, sequence, event_type, native_type, occurred_at, payload_json
             FROM events ORDER BY session_id, COALESCE(sequence, 0), id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;

        let mut count = 0u64;
        let mut cur_session = String::new();
        let mut turn_seq = 0i64;
        let mut open_user: Option<(String, Option<String>)> = None;

        for row in rows {
            let (eid, sid, _seq, etype, native, occurred, payload) = row?;
            if sid != cur_session {
                // close dangling
                if let Some((user_eid, started)) = open_user.take() {
                    self.insert_turn(&sid, turn_seq, &user_eid, None, started, None, "incomplete")?;
                    count += 1;
                }
                cur_session = sid.clone();
                turn_seq = 0;
            }

            let is_user = etype == "message"
                && (native.contains("user")
                    || native == "user"
                    || payload_role(&payload) == Some("user")
                    || native == "UserMessageCommitted");
            let is_assistant = etype == "message"
                && (native.contains("assistant")
                    || native == "assistant"
                    || payload_role(&payload) == Some("assistant")
                    || native == "AssistantMessageCommitted");

            if is_user {
                if let Some((user_eid, started)) = open_user.take() {
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &user_eid,
                        None,
                        started,
                        occurred.clone(),
                        "incomplete",
                    )?;
                    count += 1;
                    turn_seq += 1;
                }
                open_user = Some((eid, occurred));
            } else if is_assistant {
                if let Some((user_eid, started)) = open_user.take() {
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &user_eid,
                        Some(&eid),
                        started,
                        occurred,
                        "complete",
                    )?;
                    count += 1;
                    turn_seq += 1;
                } else {
                    // assistant without user — still a turn
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &eid,
                        Some(&eid),
                        occurred.clone(),
                        occurred,
                        "assistant_only",
                    )?;
                    count += 1;
                    turn_seq += 1;
                }
            }
        }
        if let Some((user_eid, started)) = open_user {
            self.insert_turn(
                &cur_session,
                turn_seq,
                &user_eid,
                None,
                started,
                None,
                "incomplete",
            )?;
            count += 1;
        }
        Ok(count)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_turn(
        &self,
        session_id: &str,
        sequence: i64,
        user_event_id: &str,
        assistant_event_id: Option<&str>,
        started: Option<String>,
        ended: Option<String>,
        status: &str,
    ) -> Result<(), crate::vault::StoreError> {
        let id = DeterministicId::from_parts(
            "turn",
            &[
                session_id,
                &sequence.to_string(),
                user_event_id,
                assistant_event_id.unwrap_or(""),
            ],
        )
        .into_string();
        let duration = match (&started, &ended) {
            (Some(s), Some(e)) => parse_duration_ms(s, e),
            _ => None,
        };
        let summary = format!("turn#{sequence} {status}");
        self.conn().execute(
            "INSERT OR REPLACE INTO turns(id, session_id, sequence, started_at, ended_at, duration_ms,
             user_event_id, assistant_event_id, status, confidence, summary, derivation_version, metadata_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,1.0,?10,?11,'{}')",
            params![
                id,
                session_id,
                sequence,
                started,
                ended,
                duration,
                user_event_id,
                assistant_event_id,
                status,
                summary,
                DERIVATION_VERSION
            ],
        )?;
        Ok(())
    }

    fn derive_branches(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        // Branch nodes = events that have children via parent_event_id fan-out
        let mut stmt = c.prepare(
            "SELECT e.session_id, e.id, e.parent_event_id
             FROM events e
             WHERE e.parent_event_id IS NOT NULL
             ORDER BY e.session_id, e.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut count = 0u64;
        let mut parent_children: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut session_of: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for row in rows {
            let (sid, eid, parent) = row?;
            parent_children
                .entry(parent.clone())
                .or_default()
                .push(eid.clone());
            session_of.insert(eid, sid);
        }
        for (parent, children) in parent_children {
            if children.len() > 1 {
                // fork: each child is a branch head candidate
                for (i, child) in children.iter().enumerate() {
                    let sid = session_of.get(child).cloned().unwrap_or_default();
                    let bid = DeterministicId::from_parts(
                        "branch",
                        &[&sid, &parent, child, &i.to_string()],
                    )
                    .into_string();
                    c.execute(
                        "INSERT OR IGNORE INTO branches(id, session_id, native_branch_id, parent_branch_id, head_event_id, is_active, metadata_json)
                         VALUES (?1,?2,?3,?4,?5,?6,?7)",
                        params![
                            bid,
                            sid,
                            child,
                            parent,
                            child,
                            if i == children.len() - 1 { 1 } else { 0 },
                            json!({"fork_parent": parent, "sibling_count": children.len()}).to_string()
                        ],
                    )?;
                    count += 1;
                }
            }
        }
        // Also create default branch per session
        let mut sstmt = c.prepare("SELECT id FROM sessions")?;
        let sids = sstmt.query_map([], |r| r.get::<_, String>(0))?;
        for sid in sids {
            let sid = sid?;
            let bid = DeterministicId::from_parts("branch", &[&sid, "main"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO branches(id, session_id, native_branch_id, parent_branch_id, head_event_id, is_active, metadata_json)
                 VALUES (?1,?2,'main',NULL,NULL,1,'{\"kind\":\"default\"}')",
                params![bid, sid],
            )?;
            count += n as u64;
        }
        Ok(count)
    }

    fn derive_correlations(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut count = 0u64;
        // Conservative: link tool_executions sharing the same tool_name+session across providers is NOT done.
        // Link events with identical content_hash across sessions as "same_content" correlation with medium confidence.
        let mut stmt = c.prepare(
            "SELECT a.id, b.id, a.content_hash_hex
             FROM events a
             JOIN events b ON a.content_hash_hex = b.content_hash_hex AND a.id < b.id
             WHERE a.session_id != b.session_id
             LIMIT 5000",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (a, b, hash) = row?;
            let id = DeterministicId::from_parts("corr", &[&a, &b, "same_content"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO correlations(id, from_id, to_id, correlation_type, confidence, evidence_json, created_at)
                 VALUES (?1,?2,?3,'same_content',0.6,?4,?5)",
                params![
                    id,
                    a,
                    b,
                    json!({"content_hash": hash, "policy": "conservative_no_merge"}).to_string(),
                    now_utc().to_rfc3339()
                ],
            )?;
            count += n as u64;
        }
        // Tool call/result already paired at ingest; reinforce as correlation
        let mut tstmt = c.prepare(
            "SELECT id, call_event_id, result_event_id FROM tool_executions
             WHERE call_event_id IS NOT NULL AND result_event_id IS NOT NULL",
        )?;
        let trows = tstmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in trows {
            let (tid, call, result) = row?;
            let id =
                DeterministicId::from_parts("corr", &[&call, &result, "tool_pair"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO correlations(id, from_id, to_id, correlation_type, confidence, evidence_json, created_at)
                 VALUES (?1,?2,?3,'tool_call_result',1.0,?4,?5)",
                params![
                    id,
                    call,
                    result,
                    json!({"tool_execution_id": tid}).to_string(),
                    now_utc().to_rfc3339()
                ],
            )?;
            count += n as u64;
        }
        Ok(count)
    }

    fn derive_usage(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, session_id, payload_json, raw_record_id FROM events
             WHERE payload_json LIKE '%token%' OR payload_json LIKE '%usage%' OR native_type LIKE '%Usage%'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, payload, raw_id) = row?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            let usage = v
                .get("usage")
                .cloned()
                .or_else(|| v.get("payload").and_then(|p| p.get("usage")).cloned())
                .unwrap_or(v.clone());
            let input = num_field(&usage, &["input_tokens", "input", "prompt_tokens"]);
            let output = num_field(&usage, &["output_tokens", "output", "completion_tokens"]);
            if input.is_none() && output.is_none() {
                continue;
            }
            let id = DeterministicId::from_parts("usage", &[&eid]).into_string();
            let model = usage
                .get("model")
                .and_then(|x| x.as_str())
                .or_else(|| v.get("model").and_then(|x| x.as_str()))
                .map(|s| s.to_string());
            c.execute(
                "INSERT OR REPLACE INTO usage_records(id, session_id, event_id, provider, model,
                 input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
                 native_cost, estimated_cost, currency, pricing_snapshot_id, raw_record_id, metadata_json)
                 VALUES (?1,?2,?3,NULL,?4,?5,?6,NULL,NULL,NULL,NULL,NULL,'USD',NULL,?7,?8)",
                params![
                    id,
                    sid,
                    eid,
                    model,
                    input,
                    output,
                    raw_id,
                    usage.to_string()
                ],
            )?;
            count += 1;
        }
        // Seed a default pricing snapshot
        c.execute(
            "INSERT OR IGNORE INTO pricing_snapshots(id, provider, model, effective_from, effective_to, currency, input_per_mtok, output_per_mtok, metadata_json)
             VALUES ('price_default', 'generic', '*', '2020-01-01T00:00:00Z', NULL, 'USD', 1.0, 3.0, '{\"note\":\"placeholder snapshot for estimates\"}')",
            [],
        )?;
        Ok(count)
    }

    fn derive_file_effects(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, session_id, payload_json, raw_record_id FROM events
             WHERE payload_json LIKE '%\"path\"%' OR payload_json LIKE '%patch%' OR native_type LIKE '%File%' OR event_type='file_effect'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, payload, raw_id) = row?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            let path = extract_path(&v);
            let Some(path) = path else { continue };
            let effect = if payload.contains("patch") || payload.contains("edit") {
                "edit"
            } else if payload.contains("write") || payload.contains("create") {
                "write"
            } else if payload.contains("delete") || payload.contains("remove") {
                "delete"
            } else {
                "touch"
            };
            let id = DeterministicId::from_parts("filefx", &[&eid, &path]).into_string();
            c.execute(
                "INSERT OR IGNORE INTO file_effects(id, session_id, event_id, repository_id, path, portable_path, effect_type, metadata_json, raw_record_id)
                 VALUES (?1,?2,?3,NULL,?4,?5,?6,?7,?8)",
                params![
                    id,
                    sid,
                    eid,
                    path,
                    path,
                    effect,
                    json!({"source":"derived"}).to_string(),
                    raw_id
                ],
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn derive_repositories(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, metadata_json FROM sessions WHERE metadata_json LIKE '%cwd%' OR metadata_json LIKE '%git%' OR metadata_json LIKE '%directory%'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut count = 0u64;
        for row in rows {
            let (sid, meta) = row?;
            let v: Value = serde_json::from_str(&meta).unwrap_or(json!({}));
            let cwd = v
                .get("cwd")
                .or_else(|| v.get("directory"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if cwd.is_empty() {
                continue;
            }
            let rid = DeterministicId::from_parts("repo", &[cwd]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO repositories(id, canonical_remote, name, root_fingerprint, metadata_json)
                 VALUES (?1, NULL, ?2, ?3, ?4)",
                params![
                    rid,
                    std::path::Path::new(cwd)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(cwd),
                    ContentHash::sha256_bytes(cwd.as_bytes()).hex,
                    json!({"cwd": cwd, "from_session": sid}).to_string()
                ],
            )?;
            count += n as u64;
            let loc = DeterministicId::from_parts("repoloc", &[&rid, cwd]).into_string();
            c.execute(
                "INSERT OR IGNORE INTO repository_locations(id, repository_id, installation_id, local_path, portable_path, branch, commit_hash, first_seen, last_seen)
                 VALUES (?1,?2,NULL,?3,?4,NULL,NULL,?5,?5)",
                params![loc, rid, cwd, cwd, now_utc().to_rfc3339()],
            )?;
        }
        Ok(count)
    }

    pub fn rebuild_search_index(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        c.execute("DELETE FROM search_docs", [])?;
        c.execute("DELETE FROM search_fts", []).ok();
        // Never index tombstoned / excluded raw evidence (anti-resurrection).
        let mut stmt = c.prepare(
            "SELECT e.id, e.session_id, e.event_type, e.native_type, e.payload_json
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.parse_state NOT IN ('excluded')
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND NOT EXISTS (
                 SELECT 1 FROM tombstones t
                 WHERE (t.entity_kind='raw_record' AND t.entity_id=r.id)
                    OR (t.entity_kind='content_hash' AND t.entity_id=r.content_hash_hex)
               )",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, etype, native, payload) = row?;
            let redacted = redact_text(&payload);
            if redacted.trim().is_empty() {
                continue;
            }
            let doc_id = DeterministicId::from_parts("sdoc", &[&eid]).into_string();
            let title = format!("{etype}/{native}");
            c.execute(
                "INSERT INTO search_docs(doc_id, session_id, event_id, kind, title, body_redacted, updated_at)
                 VALUES (?1,?2,?3,'event',?4,?5,?6)",
                params![
                    doc_id,
                    sid,
                    eid,
                    title,
                    redacted,
                    now_utc().to_rfc3339()
                ],
            )?;
            c.execute(
                "INSERT INTO search_fts(doc_id, session_id, event_id, kind, title, body)
                 VALUES (?1,?2,?3,'event',?4,?5)",
                params![doc_id, sid, eid, title, redact_text(&payload)],
            )?;
            count += 1;
        }
        // turns summaries
        let mut tstmt = c.prepare("SELECT id, session_id, summary FROM turns")?;
        let trows = tstmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in trows {
            let (tid, sid, summary) = row?;
            let body = summary.unwrap_or_default();
            if body.is_empty() {
                continue;
            }
            let doc_id = DeterministicId::from_parts("sdoc", &["turn", &tid]).into_string();
            c.execute(
                "INSERT INTO search_docs(doc_id, session_id, event_id, kind, title, body_redacted, updated_at)
                 VALUES (?1,?2,NULL,'turn',?3,?4,?5)",
                params![doc_id, sid, tid, body, now_utc().to_rfc3339()],
            )?;
            c.execute(
                "INSERT INTO search_fts(doc_id, session_id, event_id, kind, title, body)
                 VALUES (?1,?2,NULL,'turn',?3,?4)",
                params![doc_id, sid, tid, body],
            )?;
            count += 1;
        }
        Ok(count)
    }
}

fn payload_role(payload: &str) -> Option<&str> {
    if payload.contains("\"role\":\"user\"") || payload.contains("\"role\": \"user\"") {
        Some("user")
    } else if payload.contains("\"role\":\"assistant\"")
        || payload.contains("\"role\": \"assistant\"")
    {
        Some("assistant")
    } else {
        None
    }
}

fn num_field(v: &Value, keys: &[&str]) -> Option<i64> {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(n) = x.as_i64() {
                return Some(n);
            }
            if let Some(n) = x.as_f64() {
                return Some(n as i64);
            }
            if let Some(s) = x.as_str() {
                if let Ok(n) = s.parse() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn extract_path(v: &Value) -> Option<String> {
    for k in ["path", "file", "filename", "file_path", "target"] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            if s.contains('/') || s.contains('.') {
                return Some(s.to_string());
            }
        }
    }
    // nested
    if let Some(obj) = v.as_object() {
        for val in obj.values() {
            if let Some(p) = extract_path(val) {
                return Some(p);
            }
        }
    }
    None
}

fn parse_duration_ms(start: &str, end: &str) -> Option<i64> {
    let s = chrono::DateTime::parse_from_rfc3339(start).ok()?;
    let e = chrono::DateTime::parse_from_rfc3339(end).ok()?;
    Some((e - s).num_milliseconds())
}

/// Lightweight redaction for search documents — never index secrets-looking material.
pub fn redact_text(input: &str) -> String {
    let mut out = input.to_string();
    // Truncate on a UTF-8 char boundary (never mid-codepoint).
    if out.len() > 8000 {
        let mut end = 8000;
        while end > 0 && !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    // redact common secret patterns
    let patterns = [
        (
            r"(?i)(api[_-]?key|token|secret|password|authorization)\s*[:=]\s*\S+",
            "$1=[REDACTED]",
        ),
        (
            r"(?i)authorization\s*:\s*bearer\s+\S+",
            "Authorization: Bearer [REDACTED]",
        ),
        (r"(?i)bearer\s+[A-Za-z0-9\-\._~\+/=]+", "Bearer [REDACTED]"),
        (r"sk-[A-Za-z0-9]{10,}", "[REDACTED_KEY]"),
        (r"ghp_[A-Za-z0-9]{20,}", "[REDACTED_GH]"),
        (r"(?i)SECRETTOKEN[A-Za-z0-9]*", "[REDACTED]"),
    ];
    for (pat, rep) in patterns {
        if let Ok(re) = regex::Regex::new(pat) {
            out = re.replace_all(&out, rep).to_string();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_keys() {
        let s = redact_text("api_key=sk-abcdefghijklmnopqrstuvwxyz password: hunter2");
        assert!(s.contains("REDACTED"));
        assert!(!s.contains("hunter2"));
    }
}
