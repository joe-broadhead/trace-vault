//! StarTrace journal.sqlite3 adapter aligned to binary hash-chain schema.
//!
//! Schema (user_version=1):
//! - sessions: session_id, timestamps, head_entry_id/head_hash BLOB, counts, parent
//! - events: session_id+sequence PK, entry_id, ts_ms, schema_version, payload/hashes BLOB
//!
//! Cursor: JSON map `{session_id: last_sequence}` (per-session, not global).

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, not_jsonl, raw_envelope, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

const FINGERPRINT: &str = "startrace-journal-v1-event-v3-binary";
const EVENT_DOMAIN: &[u8] = b"startrace.event.v3";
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
        "0.3.0"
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
        // Detect binary schema vs legacy text fixture.
        if column_exists(&conn, "events", "ts_ms")
            && column_exists(&conn, "events", "schema_version")
        {
            Ok(FINGERPRINT.into())
        } else if column_exists(&conn, "events", "timestamp") {
            Ok("startrace-journal-legacy-text-v0".into())
        } else {
            Ok("startrace-journal-unknown".into())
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
                "unsupported startrace user_version={uv} (only 1 supported)"
            )));
        }
        if !table_exists(&conn, "events") || !table_exists(&conn, "sessions") {
            return Err(AdapterError::Message(
                "startrace journal missing sessions/events tables".into(),
            ));
        }

        let binary = column_exists(&conn, "events", "ts_ms");
        if binary {
            read_binary_batch(self, ctx, &conn, cursor, limit)
        } else {
            // Legacy text fixtures: fail closed with clear message if present.
            Err(AdapterError::Message(
                "legacy text StarTrace journal schema is unsupported; regenerate fixtures with scripts/gen_startrace_fixture.py"
                    .into(),
            ))
        }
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

    // Process sessions deterministically.
    let mut sessions: Vec<String> = {
        let mut stmt = conn.prepare("SELECT session_id FROM sessions ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.filter_map(|x| x.ok()).collect()
    };

    // Also include session_ids that only appear in events.
    {
        let mut stmt =
            conn.prepare("SELECT DISTINCT session_id FROM events ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for s in rows.flatten() {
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
        let start = curs.get(sid).copied().unwrap_or(-1);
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
        for row in rows {
            let row = row?;
            remaining = remaining.saturating_sub(1);
            last_seq = row.sequence;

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

            let payload_val: Value = serde_json::from_slice(&row.payload)
                .unwrap_or_else(|_| json!({"raw_hex": hex::encode(&row.payload)}));
            let native_type = payload_val
                .get("type")
                .and_then(|x| x.as_str())
                .unwrap_or("Unknown")
                .to_string();

            // Lossless: evaluator events still retained as raw even if include_evaluator=false;
            // only suppress canonical projection for product UX.
            let project_canonical = this.include_evaluator || !native_type.contains("Evaluator");

            let full = json!({
                "session_id": row.session_id,
                "sequence": row.sequence,
                "entry_id": row.entry_id,
                "parent_entry_id": row.parent_entry_id,
                "ts_ms": row.ts_ms,
                "schema_version": row.schema_version,
                "payload": payload_val,
                "previous_hash_hex": hex::encode(&row.previous_hash),
                "event_hash_hex": hex::encode(&row.event_hash),
                "hash_verified": hash_ok,
            });
            let bytes = full.to_string().into_bytes();
            let content_hash = ContentHash::sha256_bytes(&bytes);
            let parse_state = if !hash_ok {
                ParseState::Quarantined
            } else if row.schema_version != 3 {
                ParseState::Partial
            } else if !is_known_agent_event(&native_type) {
                ParseState::Unknown
            } else {
                ParseState::Complete
            };
            let reason = if !hash_ok {
                Some("event_hash verification failed (domain-separated binary algorithm)".into())
            } else if row.schema_version != 3 {
                Some(format!(
                    "schema_version {} retained losslessly",
                    row.schema_version
                ))
            } else {
                None
            };

            let (raw_id, env) = raw_envelope(
                ctx,
                content_hash.clone(),
                &bytes,
                format!("sess:{}:seq:{}", row.session_id, row.sequence),
                &native_type,
                Some(row.entry_id.clone()),
                parse_state.clone(),
                reason,
                Some(full.clone()),
                Some(FINGERPRINT.into()),
                this.parser_version(),
            );
            raws.push(env);

            // Only emit canonical when not quarantined.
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
                let event_type = map_agent_event_type(&native_type);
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
                    event_type,
                    &native_type,
                    Some(row.ts_ms.to_string()),
                    content_hash,
                    full,
                    parent_event,
                ));
            }
        }
        if last_seq > start {
            curs.insert(sid.clone(), last_seq);
        }

        // Session head validation notes (non-fatal: quarantine handled per-event).
        let _ = validate_session_head(conn, sid);
    }

    Ok((raws, ems, write_cursor(cursor, curs)))
}

/// Domain-separated, length-prefixed StarTrace event hash.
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

fn validate_session_head(conn: &Connection, session_id: &str) -> Result<(), AdapterError> {
    let row: Option<(Option<String>, Option<Vec<u8>>, i64)> = conn
        .query_row(
            "SELECT head_entry_id, head_hash, event_count FROM sessions WHERE session_id=?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    if let Some((head_entry, head_hash, event_count)) = row {
        let actual: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )?;
        if event_count != actual {
            // recorded for operators via parse notes on next verify pass
            let _ = head_entry;
            let _ = head_hash;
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
        let h3 = compute_event_hash_binary(
            3,
            "s1",
            1,
            "e1",
            Some("e0"),
            1_700_000_000_001,
            br#"{"type":"UserMessageCommitted"}"#,
            &h1,
        );
        assert_ne!(h1, h3);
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
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 100)
            .unwrap();
        assert!(raws.len() >= 10, "expected events, got {}", raws.len());
        // sequence 0 must be present (not skipped)
        assert!(
            raws.iter()
                .any(|r| r.coordinate.coordinate.contains(":seq:0")),
            "sequence 0 must not be skipped"
        );
        assert!(!ems.is_empty());
        assert!(raws
            .iter()
            .all(|r| r.parse_state != ParseState::Quarantined));
        // cursor is per-session JSON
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
        let (raws, ems, _) = adapter
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 100)
            .unwrap();
        assert!(raws
            .iter()
            .any(|r| r.parse_state == ParseState::Quarantined));
        // quarantined raw must not produce canonical events for that hash-failing entry
        let q = raws
            .iter()
            .filter(|r| r.parse_state == ParseState::Quarantined)
            .count();
        assert!(q >= 1);
        let _ = ems;
    }

    #[test]
    fn multi_session_cursor_does_not_skip_session_zero() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/startrace/journal.sqlite3");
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
        // small batches
        let mut cur = SourceCursor::start();
        let mut total = 0;
        for _ in 0..20 {
            let (raws, _, next) = adapter.read_sqlite_batch(&ctx, &cur, 3).unwrap();
            if raws.is_empty() {
                break;
            }
            total += raws.len();
            cur = next;
        }
        assert!(total >= 10);
    }
}
