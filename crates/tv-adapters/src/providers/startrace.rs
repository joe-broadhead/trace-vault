//! StarTrace journal.sqlite3 adapter (upstream-compatible contract).
//!
//! Hash domain: `startrace.session.event.v1` (length-prefixed fields).
//! Sessions: created_ts_ms, updated_ts_ms, has_plan, head_entry_id/head_hash, counts.
//! Events: ts_ms, schema_version, payload/previous_hash/event_hash BLOBs.
//! Cursor: JSON map `{session_id: last_sequence}` (per-session).

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, not_jsonl, raw_envelope, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

const FINGERPRINT: &str = "startrace-journal-v1-event-v1-binary";
/// Upstream domain-separated first field for event digests.
const EVENT_DOMAIN: &[u8] = b"startrace.session.event.v1";
const GENESIS_HASH: [u8; 32] = [0u8; 32];

pub struct StarTraceAdapter {
    pub include_evaluator: bool,
}

impl Default for StarTraceAdapter {
    fn default() -> Self {
        Self {
            include_evaluator: true,
        }
    }
}

impl Adapter for StarTraceAdapter {
    fn name(&self) -> &str {
        "startrace"
    }
    fn parser_version(&self) -> &str {
        "0.4.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "startrace".into(),
            provider: "startrace".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["sqlite_db".into()],
            supports_branches: true,
            supports_subagents: true,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into(), "evidence".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec![FINGERPRINT.into()],
        }
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let uv: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap_or(0);
        if uv != 1 {
            return Ok(format!("startrace-journal-unsupported-user_version={uv}"));
        }
        if column_exists(&conn, "events", "ts_ms")
            && column_exists(&conn, "sessions", "created_ts_ms")
            && column_exists(&conn, "sessions", "has_plan")
        {
            Ok(FINGERPRINT.into())
        } else {
            Ok("startrace-journal-schema-mismatch".into())
        }
    }
    fn normalize_jsonl(
        &self,
        _ctx: &AdapterContext,
        _line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        Err(not_jsonl())
    }
    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let uv: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap_or(0);
        if uv != 1 {
            return Err(AdapterError::Message(format!(
                "unsupported startrace user_version={uv}"
            )));
        }
        if !table_exists(&conn, "events") || !table_exists(&conn, "sessions") {
            return Err(AdapterError::Message(
                "startrace journal missing sessions/events".into(),
            ));
        }
        if !column_exists(&conn, "events", "ts_ms")
            || !column_exists(&conn, "sessions", "created_ts_ms")
        {
            return Err(AdapterError::Message(
                "startrace schema mismatch: need ts_ms / created_ts_ms / has_plan (regenerate fixtures)"
                    .into(),
            ));
        }
        read_binary_batch(self, ctx, &conn, cursor, limit)
    }
}

fn read_binary_batch(
    this: &StarTraceAdapter,
    ctx: &AdapterContext,
    conn: &Connection,
    cursor: &SourceCursor,
    limit: usize,
) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
    let mut curs = parse_cursor(cursor);
    let mut raws = Vec::new();
    let mut ems = Vec::new();
    let mut remaining = limit;

    let mut sessions: Vec<String> = {
        let mut stmt = conn.prepare("SELECT session_id FROM sessions ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.filter_map(|x| x.ok()).collect()
    };
    {
        let mut stmt =
            conn.prepare("SELECT DISTINCT session_id FROM events ORDER BY session_id")?;
        for s in stmt.query_map([], |r| r.get::<_, String>(0))?.flatten() {
            if !sessions.contains(&s) {
                sessions.push(s);
            }
        }
        sessions.sort();
    }

    for sid in &sessions {
        if remaining == 0 {
            break;
        }

        // Incremental session-row observation (audit): not only on empty cursor.
        // Cursor key `sid#meta` stores last observed updated_ts_ms; re-emit when it changes.
        let meta_key = format!("{sid}#meta");
        if remaining > 0 {
            if let Some((updated_ts, env, session_em)) =
                load_session_meta_if_new(ctx, conn, this.parser_version(), sid, &curs)?
            {
                raws.push(env);
                ems.push(session_em);
                remaining = remaining.saturating_sub(1);
                curs.insert(meta_key, updated_ts);
            }
        }
        if remaining == 0 {
            break;
        }

        // Session-level integrity: note failures, but NEVER skip native event rows.
        // Emit the integrity marker at most once per session (cursor key `sid#head`).
        let head_key = format!("{sid}#head");
        let head_err = validate_session_head(conn, sid).err();
        if let Some(ref note) = head_err {
            #[allow(clippy::map_entry)]
            if !curs.contains_key(&head_key) {
                let bytes = note.clone().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (_raw_id, env) = raw_envelope(
                    ctx,
                    hash,
                    &bytes,
                    format!("sess:{sid}:head:g{}", ctx.source.generation.max(1)),
                    "session_integrity",
                    Some(sid.clone()),
                    ParseState::Quarantined,
                    Some(note.clone()),
                    None,
                    Some(FINGERPRINT.into()),
                    this.parser_version(),
                );
                raws.push(env);
                remaining = remaining.saturating_sub(1);
                // Mark marker as emitted so subsequent batches converge (re-P1-1).
                curs.insert(head_key, 1);
            }
        }
        if remaining == 0 {
            break;
        }

        let start = curs.get(sid).copied().unwrap_or(-1);
        // Load previous event hash for chain continuity when start >= 0
        let mut chain_prev: Vec<u8> = if start < 0 {
            GENESIS_HASH.to_vec()
        } else {
            conn.query_row(
                "SELECT event_hash FROM events WHERE session_id=?1 AND sequence=?2",
                rusqlite::params![sid, start],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| GENESIS_HASH.to_vec())
        };

        let mut stmt = conn.prepare(
            "SELECT sequence, entry_id, parent_entry_id, ts_ms, schema_version,
                    payload, previous_hash, event_hash
             FROM events
             WHERE session_id=?1 AND sequence > ?2
             ORDER BY sequence ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(rusqlite::params![sid, start, remaining as i64], |r| {
            Ok(EventRow {
                session_id: sid.clone(),
                sequence: r.get(0)?,
                entry_id: r.get(1)?,
                parent_entry_id: r.get(2)?,
                ts_ms: r.get(3)?,
                schema_version: r.get(4)?,
                payload: r.get(5)?,
                previous_hash: r.get(6)?,
                event_hash: r.get(7)?,
            })
        })?;

        let mut last_seq = start;
        let mut expect_seq = start + 1;
        for row in rows {
            let row = row?;
            remaining = remaining.saturating_sub(1);
            last_seq = row.sequence;

            // Sequence continuity
            let seq_ok = row.sequence == expect_seq;
            expect_seq = row.sequence + 1;

            // Chain continuity: stored previous_hash must equal prior event_hash
            let chain_ok = row.previous_hash.as_slice() == chain_prev.as_slice();

            let expected = compute_event_hash_binary(
                row.schema_version as u32,
                &row.session_id,
                row.sequence as u64,
                &row.entry_id,
                row.parent_entry_id.as_deref(),
                row.ts_ms,
                &row.payload,
                &row.previous_hash,
            );
            let hash_ok = expected.as_slice() == row.event_hash.as_slice();
            chain_prev = row.event_hash.clone();

            // Preserve exact payload BLOB as raw record body (not re-serialized JSON).
            let content_hash = ContentHash::sha256_bytes(&row.payload);
            let payload_val: Value = serde_json::from_slice(&row.payload)
                .unwrap_or_else(|_| json!({"raw_hex": hex::encode(&row.payload)}));
            let native_type = payload_val
                .get("type")
                .and_then(|x| x.as_str())
                .unwrap_or("Unknown")
                .to_string();

            let project_canonical = this.include_evaluator || !native_type.contains("Evaluator");

            let mut reasons = Vec::new();
            if let Some(ref note) = head_err {
                reasons.push(format!("session_head: {note}"));
            }
            if !hash_ok {
                reasons.push("event_hash verification failed".into());
            }
            if !chain_ok {
                reasons.push("hash chain discontinuity (previous_hash != prior event_hash)".into());
            }
            if !seq_ok {
                reasons.push(format!(
                    "sequence discontinuity expected {expect_seq} got {}",
                    row.sequence
                ));
            }
            if row.schema_version != 3 {
                reasons.push(format!("schema_version {}", row.schema_version));
            }

            let parse_state = if head_err.is_some() || !hash_ok || !chain_ok || !seq_ok {
                ParseState::Quarantined
            } else if row.schema_version != 3 {
                ParseState::Partial
            } else if !is_known_agent_event(&native_type) {
                ParseState::Unknown
            } else {
                ParseState::Complete
            };

            let meta = json!({
                "session_id": row.session_id,
                "sequence": row.sequence,
                "entry_id": row.entry_id,
                "parent_entry_id": row.parent_entry_id,
                "ts_ms": row.ts_ms,
                "schema_version": row.schema_version,
                "previous_hash_hex": hex::encode(&row.previous_hash),
                "event_hash_hex": hex::encode(&row.event_hash),
                "hash_verified": hash_ok,
                "chain_ok": chain_ok,
                "seq_ok": seq_ok,
            });

            let (raw_id, env) = raw_envelope(
                ctx,
                content_hash.clone(),
                &row.payload, // exact BLOB
                format!(
                    "sess:{}:seq:{}:g{}",
                    row.session_id,
                    row.sequence,
                    ctx.source.generation.max(1)
                ),
                &native_type,
                Some(row.entry_id.clone()),
                parse_state.clone(),
                if reasons.is_empty() {
                    None
                } else {
                    Some(reasons.join("; "))
                },
                Some(meta.clone()),
                Some(FINGERPRINT.into()),
                this.parser_version(),
            );
            raws.push(env);

            if parse_state != ParseState::Quarantined && project_canonical {
                let csid = session_id(&ctx.installation_id, "startrace", &row.session_id);
                let parent_sess: Option<String> = conn
                    .query_row(
                        "SELECT parent_session_id FROM sessions WHERE session_id=?1",
                        [&row.session_id],
                        |r| r.get(0),
                    )
                    .ok()
                    .flatten();
                ems.push(emit_session(
                    &raw_id,
                    "startrace",
                    &csid,
                    Some(row.session_id.clone()),
                    parent_sess.map(|p| session_id(&ctx.installation_id, "startrace", &p)),
                    json!({"source":"startrace-journal","ts_ms": row.ts_ms}),
                ));
                let parent_event = row
                    .parent_entry_id
                    .as_ref()
                    .map(|p| event_id(&csid, &["entry", p]));
                let eid = event_id(&csid, &["entry", &row.entry_id]);
                ems.push(emit_event(
                    &raw_id,
                    &eid,
                    &csid,
                    Some(row.sequence),
                    map_agent_event_type(&native_type),
                    &native_type,
                    Some(row.ts_ms.to_string()),
                    content_hash,
                    payload_val,
                    parent_event,
                ));
            }
        }
        if last_seq > start {
            curs.insert(sid.clone(), last_seq);
        }
    }

    Ok((raws, ems, write_cursor(cursor, curs)))
}

/// Load one session meta row if not yet observed at this `updated_ts_ms`.
fn load_session_meta_if_new(
    ctx: &AdapterContext,
    conn: &Connection,
    parser_version: &str,
    sid: &str,
    curs: &BTreeMap<String, i64>,
) -> Result<Option<(i64, RawRecordEnvelope, CanonicalEmission)>, AdapterError> {
    let meta_key = format!("{sid}#meta");
    #[allow(clippy::type_complexity)]
    let row: Option<(
        i64,
        i64,
        Option<String>,
        Option<Vec<u8>>,
        i64,
        i64,
        Option<String>,
        i64,
    )> = conn
        .query_row(
            "SELECT created_ts_ms, updated_ts_ms, head_entry_id, head_hash,
                    event_count, byte_count, parent_session_id, has_plan
             FROM sessions WHERE session_id=?1",
            [sid],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((created, updated, head_e, head_h, ec, bc, parent, has_plan)) = row else {
        // Session only exists via events — no meta row.
        return Ok(None);
    };
    if curs.get(&meta_key).copied() == Some(updated) {
        return Ok(None);
    }
    let payload = json!({
        "session_id": sid,
        "created_ts_ms": created,
        "updated_ts_ms": updated,
        "head_entry_id": head_e,
        "head_hash_hex": head_h.as_ref().map(hex::encode),
        "event_count": ec,
        "byte_count": bc,
        "parent_session_id": parent,
        "has_plan": has_plan,
    });
    let bytes = payload.to_string().into_bytes();
    let hash = ContentHash::sha256_bytes(&bytes);
    // Include updated_ts so session renames/updates are distinct physical observations.
    let (raw_id, env) = raw_envelope(
        ctx,
        hash,
        &bytes,
        format!(
            "sess:{sid}:meta:{updated}:g{}",
            ctx.source.generation.max(1)
        ),
        "session",
        Some(sid.to_string()),
        ParseState::Complete,
        None,
        Some(payload.clone()),
        Some(FINGERPRINT.into()),
        parser_version,
    );
    let csid = session_id(&ctx.installation_id, "startrace", sid);
    let em = emit_session(
        &raw_id,
        "startrace",
        &csid,
        Some(sid.to_string()),
        parent.map(|p| session_id(&ctx.installation_id, "startrace", &p)),
        payload,
    );
    Ok(Some((updated, env, em)))
}

/// Domain-separated, length-prefixed StarTrace event hash (upstream domain).
#[allow(clippy::too_many_arguments)]
pub fn compute_event_hash_binary(
    schema_version: u32,
    session_id: &str,
    sequence: u64,
    entry_id: &str,
    parent_entry_id: Option<&str>,
    ts_ms: i64,
    payload: &[u8],
    previous_hash: &[u8],
) -> [u8; 32] {
    let mut h = Sha256::new();
    put_lp(&mut h, EVENT_DOMAIN);
    put_lp(&mut h, &schema_version.to_be_bytes());
    put_lp(&mut h, session_id.as_bytes());
    put_lp(&mut h, &sequence.to_be_bytes());
    put_lp(&mut h, entry_id.as_bytes());
    put_lp(&mut h, parent_entry_id.unwrap_or("").as_bytes());
    put_lp(&mut h, &ts_ms.to_be_bytes());
    put_lp(&mut h, payload);
    let prev = if previous_hash.is_empty() {
        &GENESIS_HASH[..]
    } else {
        previous_hash
    };
    put_lp(&mut h, prev);
    let out = h.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn put_lp(h: &mut Sha256, data: &[u8]) {
    h.update((data.len() as u64).to_be_bytes());
    h.update(data);
}

fn validate_session_head(conn: &Connection, session_id: &str) -> Result<(), String> {
    let row: (Option<String>, Option<Vec<u8>>, i64, i64) = conn
        .query_row(
            "SELECT head_entry_id, head_hash, event_count, byte_count FROM sessions WHERE session_id=?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(|e| e.to_string())?;
    let (head_entry, head_hash, event_count, byte_count) = row;
    let actual: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if event_count != actual {
        return Err(format!(
            "session {session_id} event_count={event_count} actual={actual}"
        ));
    }
    let actual_bytes: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(length(payload)),0) FROM events WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if byte_count != actual_bytes {
        return Err(format!(
            "session {session_id} byte_count={byte_count} actual={actual_bytes}"
        ));
    }
    if let (Some(he), Some(hh)) = (head_entry, head_hash) {
        let last: Option<(String, Vec<u8>)> = conn
            .query_row(
                "SELECT entry_id, event_hash FROM events WHERE session_id=?1 ORDER BY sequence DESC LIMIT 1",
                [session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        if let Some((eid, eh)) = last {
            if eid != he {
                return Err(format!(
                    "session {session_id} head_entry_id mismatch expected {he} got {eid}"
                ));
            }
            if eh != hh {
                return Err(format!("session {session_id} head_hash mismatch"));
            }
        }
    }
    Ok(())
}

fn parse_cursor(cursor: &SourceCursor) -> BTreeMap<String, i64> {
    if cursor.position.is_empty() || cursor.position == "0" {
        return BTreeMap::new();
    }
    serde_json::from_str(&cursor.position).unwrap_or_default()
}

fn write_cursor(prev: &SourceCursor, map: BTreeMap<String, i64>) -> SourceCursor {
    SourceCursor {
        position: serde_json::to_string(&map).unwrap_or_else(|_| "{}".into()),
        generation: prev.generation,
        content_fingerprint: prev.content_fingerprint.clone(),
    }
}

struct EventRow {
    session_id: String,
    sequence: i64,
    entry_id: String,
    parent_entry_id: Option<String>,
    ts_ms: i64,
    schema_version: i64,
    payload: Vec<u8>,
    previous_hash: Vec<u8>,
    event_hash: Vec<u8>,
}

fn is_known_agent_event(ty: &str) -> bool {
    matches!(
        ty,
        "SessionStarted"
            | "UserMessageCommitted"
            | "ModelRequestStarted"
            | "ProviderAttemptStarted"
            | "ProviderAttemptAbandoned"
            | "AssistantMessageCommitted"
            | "ActionRequested"
            | "ActionEvidence"
            | "EvaluatorReceipt"
            | "Checkpoint"
            | "SessionTerminated"
            | "CompactionCommitted"
            | "PlanUpdated"
            | "ToolResultCommitted"
            | "ProviderError"
            | "AssignmentCommitted"
    ) || ty.ends_with("Committed")
        || ty.ends_with("Started")
        || ty.ends_with("Receipt")
}

fn map_agent_event_type(ty: &str) -> &'static str {
    match ty {
        "SessionStarted" => "session_start",
        "UserMessageCommitted" | "AssistantMessageCommitted" => "message",
        "ProviderAttemptStarted" | "ProviderAttemptAbandoned" => "provider_attempt",
        "ModelRequestStarted" => "model_request",
        "ActionRequested" | "ActionEvidence" => "action",
        "EvaluatorReceipt" => "evaluation",
        "Checkpoint" => "checkpoint",
        "SessionTerminated" => "session_end",
        "CompactionCommitted" => "compaction",
        _ => "startrace_event",
    }
}

fn open_ro(path: &std::path::Path) -> Result<Connection, AdapterError> {
    let uri = format!(
        "file:{}?mode=ro",
        path.display().to_string().replace(' ', "%20")
    );
    Ok(Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?)
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

fn column_exists(conn: &Connection, table: &str, col: &str) -> bool {
    let mut stmt = match conn.prepare(&format!("PRAGMA table_info({table})")) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let rows = stmt.query_map([], |r| r.get::<_, String>(1));
    match rows {
        Ok(iter) => iter.flatten().any(|c| c == col),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tv_domain::source::{SourceKind, SourceObject};

    #[test]
    fn domain_is_upstream_session_event_v1() {
        assert_eq!(EVENT_DOMAIN, b"startrace.session.event.v1");
    }

    #[test]
    fn binary_hash_is_stable() {
        let h1 = compute_event_hash_binary(
            3,
            "s1",
            0,
            "e0",
            None,
            1_700_000_000_000,
            br#"{"type":"SessionStarted"}"#,
            &GENESIS_HASH,
        );
        let h2 = compute_event_hash_binary(
            3,
            "s1",
            0,
            "e0",
            None,
            1_700_000_000_000,
            br#"{"type":"SessionStarted"}"#,
            &GENESIS_HASH,
        );
        assert_eq!(h1, h2);
    }

    #[test]
    fn fixture_journal_ingests_and_verifies_hashes() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/startrace/journal.sqlite3");
        assert!(
            path.exists(),
            "fixture missing; run scripts/gen_startrace_fixture.py"
        );
        let adapter = StarTraceAdapter::default();
        let ctx = AdapterContext {
            installation_id: "inst".into(),
            source: SourceObject {
                id: "src".into(),
                installation_id: "inst".into(),
                provider: "startrace".into(),
                kind: SourceKind::SqliteDb,
                path: path.clone(),
                portable_path: "journal.sqlite3".into(),
                schema_fingerprint: None,
                generation: 1,
                size_bytes: None,
                mtime_ms: None,
            },
            ingest_run_id: "run".into(),
            parser_version: adapter.parser_version().into(),
            read_path: path,
        };
        assert_eq!(adapter.schema_fingerprint(&ctx).unwrap(), FINGERPRINT);
        let (raws, ems, cur) = adapter
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 200)
            .unwrap();
        assert!(raws.len() >= 10, "expected events, got {}", raws.len());
        // session meta raws present
        assert!(raws.iter().any(|r| r.native_type == "session"));
        assert!(raws
            .iter()
            .any(|r| r.coordinate.coordinate.contains(":seq:0")));
        assert!(!ems.is_empty());
        assert!(raws
            .iter()
            .filter(|r| r.coordinate.coordinate.contains(":seq:"))
            .all(|r| r.parse_state != ParseState::Quarantined));
        let map: BTreeMap<String, i64> = serde_json::from_str(&cur.position).unwrap();
        assert!(!map.is_empty());
    }

    #[test]
    fn corrupt_journal_quarantines() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/startrace/journal-corrupt.sqlite3");
        assert!(path.exists());
        let adapter = StarTraceAdapter::default();
        let ctx = AdapterContext {
            installation_id: "inst".into(),
            source: SourceObject {
                id: "src".into(),
                installation_id: "inst".into(),
                provider: "startrace".into(),
                kind: SourceKind::SqliteDb,
                path: path.clone(),
                portable_path: "journal-corrupt.sqlite3".into(),
                schema_fingerprint: None,
                generation: 1,
                size_bytes: None,
                mtime_ms: None,
            },
            ingest_run_id: "run".into(),
            parser_version: adapter.parser_version().into(),
            read_path: path,
        };
        let (raws, _, _) = adapter
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 200)
            .unwrap();
        assert!(raws
            .iter()
            .any(|r| r.parse_state == ParseState::Quarantined));
    }
}
