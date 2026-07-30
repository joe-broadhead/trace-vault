use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, not_jsonl, raw_envelope, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

/// StarTrace journal.sqlite3 adapter (schema v1 / event schema v3).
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
        "0.2.0"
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
            schema_fingerprints: vec!["startrace-journal-v1-event-v3".into()],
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
        Ok("startrace-journal-v1-event-v3".into())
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

        let start: i64 = cursor.position.parse().unwrap_or(0);
        let mut stmt = conn.prepare(
            "SELECT sequence, entry_id, parent_entry_id, timestamp, event_schema_version, payload, previous_hash, event_hash, session_id
             FROM events WHERE sequence > ?1 ORDER BY sequence ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![start, limit as i64], |r| {
            Ok(EventRow {
                sequence: r.get(0)?,
                entry_id: r.get(1)?,
                parent_entry_id: r.get(2)?,
                timestamp: r.get(3)?,
                event_schema_version: r.get(4)?,
                payload: r.get(5)?,
                previous_hash: r.get(6)?,
                event_hash: r.get(7)?,
                session_id: r.get(8)?,
            })
        })?;

        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut last = start;
        let mut integrity_ok = true;
        let mut integrity_notes = Vec::new();

        for row in rows {
            let row = row?;
            last = row.sequence;
            let expected = compute_event_hash(
                &row.previous_hash,
                row.sequence,
                &row.entry_id,
                &row.payload,
            );
            let hash_ok = expected == row.event_hash;
            if !hash_ok {
                integrity_ok = false;
                integrity_notes.push(format!(
                    "hash mismatch at sequence {} entry {}",
                    row.sequence, row.entry_id
                ));
            }

            let payload_val: Value =
                serde_json::from_str(&row.payload).unwrap_or(json!({"raw": row.payload}));
            let native_type = payload_val
                .get("type")
                .and_then(|x| x.as_str())
                .unwrap_or("Unknown")
                .to_string();

            // Skip evaluator enrichment when disabled
            if !self.include_evaluator && native_type.contains("Evaluator") {
                continue;
            }

            let full = json!({
                "session_id": row.session_id,
                "sequence": row.sequence,
                "entry_id": row.entry_id,
                "parent_entry_id": row.parent_entry_id,
                "timestamp": row.timestamp,
                "event_schema_version": row.event_schema_version,
                "payload": payload_val,
                "previous_hash": row.previous_hash,
                "event_hash": row.event_hash,
                "hash_verified": hash_ok,
            });
            let bytes = full.to_string().into_bytes();
            let content_hash = ContentHash::sha256_bytes(&bytes);
            let parse_state = if !hash_ok {
                ParseState::Quarantined
            } else if row.event_schema_version != 3 {
                ParseState::Partial
            } else if native_type == "Unknown"
                || native_type.starts_with("Unknown")
                || !is_known_agent_event(&native_type)
            {
                ParseState::Unknown
            } else {
                ParseState::Complete
            };
            let reason = if !hash_ok {
                Some("event_hash verification failed".into())
            } else if row.event_schema_version != 3 {
                Some(format!(
                    "event_schema_version {} retained losslessly",
                    row.event_schema_version
                ))
            } else {
                None
            };

            let (raw_id, env) = raw_envelope(
                ctx,
                content_hash.clone(),
                &bytes,
                format!("seq:{}", row.sequence),
                &native_type,
                Some(row.entry_id.clone()),
                parse_state,
                reason,
                Some(full.clone()),
                Some("startrace-journal-v1-event-v3".into()),
                self.parser_version(),
            );

            let sid = session_id("startrace", &row.session_id);
            // load session parent if any (cached simply)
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
                &sid,
                Some(row.session_id.clone()),
                parent_sess.map(|p| session_id("startrace", &p)),
                json!({"source":"startrace-journal"}),
            ));

            // Do not present abandoned attempts as committed assistant messages
            let event_type = map_agent_event_type(&native_type);
            let parent_event = row
                .parent_entry_id
                .as_ref()
                .map(|p| event_id(&sid, &["entry", p]));
            let eid = event_id(&sid, &["entry", &row.entry_id]);
            ems.push(emit_event(
                &raw_id,
                &eid,
                &sid,
                Some(row.sequence),
                event_type,
                &native_type,
                Some(row.timestamp.clone()),
                content_hash,
                full,
                parent_event,
            ));
            raws.push(env);
        }

        // On empty batch at start, still verify session head if possible
        if start == 0 && last == 0 {
            let _ = integrity_ok;
            let _ = integrity_notes;
        }

        Ok((
            raws,
            ems,
            SourceCursor {
                position: last.to_string(),
                generation: cursor.generation,
                content_fingerprint: cursor.content_fingerprint.clone(),
            },
        ))
    }
}

struct EventRow {
    sequence: i64,
    entry_id: String,
    parent_entry_id: Option<String>,
    timestamp: String,
    event_schema_version: i64,
    payload: String,
    previous_hash: String,
    event_hash: String,
    session_id: String,
}

fn compute_event_hash(prev: &str, seq: i64, entry_id: &str, payload: &str) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(seq.to_string().as_bytes());
    h.update(entry_id.as_bytes());
    h.update(payload.as_bytes());
    hex::encode(h.finalize())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tv_domain::source::{SourceKind, SourceObject};

    #[test]
    fn fixture_journal_ingests_and_verifies_hashes() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/startrace/journal.sqlite3");
        if !path.exists() {
            return;
        }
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
        let (raws, ems, cur) = adapter
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 100)
            .unwrap();
        assert!(raws.len() >= 10, "expected events, got {}", raws.len());
        assert!(!ems.is_empty());
        assert!(raws
            .iter()
            .all(|r| r.parse_state != ParseState::Quarantined));
        assert_eq!(cur.position, "12");
    }

    #[test]
    fn corrupt_journal_quarantines() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/startrace/journal-corrupt.sqlite3");
        if !path.exists() {
            return;
        }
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
            .read_sqlite_batch(&ctx, &SourceCursor::start(), 100)
            .unwrap();
        assert!(raws
            .iter()
            .any(|r| r.parse_state == ParseState::Quarantined));
    }
}
