use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, jsonl_base, raw_envelope, rowid_coord, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

/// OpenClaw: SQLite gateway/agent state + legacy JSONL session transcripts.
pub struct OpenClawAdapter;

impl Adapter for OpenClawAdapter {
    fn name(&self) -> &str {
        "openclaw"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "openclaw".into(),
            provider: "openclaw".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["sqlite_db".into(), "jsonl_file".into()],
            supports_branches: true,
            supports_subagents: true,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["openclaw-sqlite-v1".into(), "openclaw-jsonl-v3".into()],
        }
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        if ctx
            .read_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.contains("jsonl"))
            .unwrap_or(false)
            || ctx.read_path.to_string_lossy().contains(".jsonl")
        {
            return Ok("openclaw-jsonl-v3".into());
        }
        let conn = open_ro(&ctx.read_path)?;
        let ver: String = conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key='schema_version' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| "unknown".into());
        Ok(format!("openclaw-sqlite-v1:schema={ver}"))
    }
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        // Same shape as Pi session JSONL
        let parser = self.parser_version();
        jsonl_base(
            ctx,
            line,
            "openclaw",
            "openclaw-jsonl-v3",
            parser,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let native_id = v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string());
                let sess = v
                    .get("sessionId")
                    .or_else(|| v.get("session_id"))
                    .or_else(|| v.get("id").filter(|_| ty == "session"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("src:{}", ctx.source.id));
                let sid = session_id(&ctx.installation_id, provider, &sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess.clone()),
                    None,
                    json!({"source":"openclaw-jsonl"}),
                )];
                let parent = v
                    .get("parentId")
                    .and_then(|x| x.as_str())
                    .map(|p| event_id(&sid, &["native", p]));
                let eid = event_id(&sid, &["native", native_id.as_deref().unwrap_or(hash)]);
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    None,
                    if ty == "message" { "message" } else { &ty },
                    &ty,
                    v.get("timestamp")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string()),
                    ContentHash {
                        algo: HashAlgo::Sha256,
                        hex: hash.into(),
                    },
                    v.clone(),
                    parent,
                ));
                (ty, ParseState::Complete, None, native_id, emissions)
            },
        )
    }
    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let fp = self.schema_fingerprint(ctx).ok();
        // Composite HWM: always visit BOTH acp_replay_events and subagent_runs
        // when present (audit: if/else if dropped subagents when acp exists).
        let mut hw = parse_openclaw_hw(cursor, &conn);
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        if remaining > 0 && table_exists(&conn, "acp_replay_events") {
            let mut stmt = conn.prepare(
                "SELECT rowid, session_id, seq, type, payload FROM acp_replay_events WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.acp, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (rowid, sess, seq, ty, payload) = row?;
                hw.acp = rowid;
                remaining = remaining.saturating_sub(1);
                let data: Value = serde_json::from_str(&payload).unwrap_or(json!({"raw": payload}));
                // Full native row projection including rowid (audit re-P0-13).
                let full = json!({
                    "rowid": rowid,
                    "session_id": sess,
                    "seq": seq,
                    "type": ty,
                    "payload": data
                });
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("acp_replay", rowid, ctx.source.generation),
                    &ty,
                    Some(format!("{sess}:{seq}")),
                    ParseState::Complete,
                    None,
                    Some(full.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "openclaw", &sess);
                ems.push(emit_session(
                    &raw_id,
                    "openclaw",
                    &sid,
                    Some(sess),
                    None,
                    json!({"source":"openclaw-sqlite"}),
                ));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["replay", &seq.to_string()]),
                    &sid,
                    Some(seq),
                    "event",
                    &ty,
                    None,
                    hash,
                    full,
                    None,
                ));
                raws.push(env);
            }
        }

        if remaining > 0 && table_exists(&conn, "subagent_runs") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_session_id, status, meta_json FROM subagent_runs WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.subagent, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, parent, status, meta) = row?;
                hw.subagent = rowid;
                remaining = remaining.saturating_sub(1);
                let payload = json!({
                    "rowid": rowid,
                    "id": id,
                    "parent_session_id": parent,
                    "status": status,
                    "meta": meta
                });
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("subagent", rowid, ctx.source.generation),
                    "subagent_run",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(
                    &ctx.installation_id,
                    "openclaw",
                    parent.as_deref().unwrap_or(&id),
                );
                ems.push(emit_session(
                    &raw_id,
                    "openclaw",
                    &sid,
                    parent,
                    None,
                    json!({"subagent": id, "status": status}),
                ));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["subagent", &id]),
                    &sid,
                    Some(rowid),
                    "subagent",
                    "subagent_run",
                    None,
                    hash,
                    payload,
                    None,
                ));
                raws.push(env);
            }
        }

        Ok((
            raws,
            ems,
            SourceCursor {
                position: hw.to_position(),
                generation: cursor.generation,
                content_fingerprint: cursor.content_fingerprint.clone(),
            },
        ))
    }
}

#[derive(Debug, Default)]
struct OpenClawHw {
    acp: i64,
    subagent: i64,
}

impl OpenClawHw {
    /// Persist keys that match raw coordinate table prefixes (`acp_replay:rowid:N`).
    /// Legacy `acp` is still accepted on read (audit re-P1 OpenClaw HWM naming).
    fn to_position(&self) -> String {
        json!({"acp_replay": self.acp, "subagent": self.subagent}).to_string()
    }
}

fn parse_openclaw_hw(cursor: &SourceCursor, conn: &Connection) -> OpenClawHw {
    let pos = cursor.position.as_str();
    if pos.is_empty() || pos == "0" || pos == "{}" {
        return OpenClawHw::default();
    }
    if let Ok(v) = serde_json::from_str::<Value>(pos) {
        if let Some(o) = v.as_object() {
            // Prefer acp_replay; fall back to legacy "acp" key.
            let acp = o
                .get("acp_replay")
                .or_else(|| o.get("acp"))
                .and_then(|x| x.as_i64())
                .unwrap_or(0);
            return OpenClawHw {
                acp,
                subagent: o.get("subagent").and_then(|x| x.as_i64()).unwrap_or(0),
            };
        }
    }
    // Legacy bare rowid was for acp only — keep acp high water, still scan subagents from 0
    if let Ok(n) = pos.parse::<i64>() {
        return OpenClawHw {
            acp: n,
            subagent: 0,
        };
    }
    let _ = conn;
    OpenClawHw::default()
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
