use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_to_emissions, emit_event, emit_session, event_id, not_jsonl, raw_envelope,
    rowid_coord, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct HermesAdapter;

impl Adapter for HermesAdapter {
    fn name(&self) -> &str {
        "hermes"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "hermes".into(),
            provider: "hermes".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["sqlite_db".into()],
            supports_branches: true,
            supports_subagents: true,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["hermes-state-v1".into()],
        }
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let ver: i64 = conn
            .query_row("SELECT version FROM schema_version LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        Ok(format!("hermes-state-v1:schema={ver}"))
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
        // Composite HWM — always revisit sessions AND messages (audit: one-way
        // messages:N cursor made new empty sessions invisible forever).
        let mut hw = parse_hw(cursor, &conn);
        let fp = self.schema_fingerprint(ctx).ok();
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        if remaining > 0 && table_exists(&conn, "sessions") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_session_id, model, started_at, ended_at, title, cwd, message_count, tool_call_count
                 FROM sessions WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.sessions, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, parent, model, started, ended, title, cwd, mc, tc) = row?;
                hw.sessions = rowid;
                remaining = remaining.saturating_sub(1);
                // Full native row projection including rowid (audit re-P0 lossless).
                let payload = json!({
                    "rowid": rowid,
                    "id": id, "parent_session_id": parent, "model": model,
                    "started_at": started, "ended_at": ended, "title": title, "cwd": cwd,
                    "message_count": mc, "tool_call_count": tc
                });
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash,
                    &bytes,
                    rowid_coord("sessions", rowid, ctx.source.generation),
                    "session",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "hermes", &id);
                ems.push(emit_session(
                    &raw_id,
                    "hermes",
                    &sid,
                    Some(id),
                    parent.map(|p| session_id(&ctx.installation_id, "hermes", &p)),
                    payload,
                ));
                raws.push(env);
            }
        }

        if remaining > 0 && table_exists(&conn, "messages") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, finish_reason, active
                 FROM messages WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.messages, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<i64>>(10)?,
                ))
            })?;
            for row in rows {
                let (
                    rowid,
                    id,
                    sess,
                    role,
                    content,
                    tool_call_id,
                    tool_calls,
                    tool_name,
                    ts,
                    fr,
                    active,
                ) = row?;
                hw.messages = rowid;
                remaining = remaining.saturating_sub(1);
                let payload = json!({
                    "rowid": rowid,
                    "id": id, "session_id": sess, "role": role, "content": content,
                    "tool_call_id": tool_call_id, "tool_calls": tool_calls, "tool_name": tool_name,
                    "timestamp": ts, "finish_reason": fr, "active": active
                });
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("messages", rowid, ctx.source.generation),
                    "message",
                    Some(id.to_string()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "hermes", &sess);
                ems.push(emit_session(
                    &raw_id,
                    "hermes",
                    &sid,
                    Some(sess),
                    None,
                    json!({}),
                ));
                apply_handoff_to_emissions(&payload, &mut ems);
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["msg", &id.to_string()]),
                    &sid,
                    Some(rowid),
                    "message",
                    &role,
                    ts,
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
struct Hw {
    sessions: i64,
    messages: i64,
}

impl Hw {
    fn to_position(&self) -> String {
        json!({"sessions": self.sessions, "messages": self.messages}).to_string()
    }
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

fn parse_hw(cursor: &SourceCursor, _conn: &Connection) -> Hw {
    let pos = cursor.position.as_str();
    if pos.is_empty() || pos == "0" {
        return Hw::default();
    }
    if let Ok(v) = serde_json::from_str::<Value>(pos) {
        if let Some(o) = v.as_object() {
            return Hw {
                sessions: o.get("sessions").and_then(|x| x.as_i64()).unwrap_or(0),
                messages: o.get("messages").and_then(|x| x.as_i64()).unwrap_or(0),
            };
        }
    }
    // Legacy one-way cursors: only trust the named table; never set the other to
    // current source MAX (that skips backlog created while the old cursor was stuck).
    if let Some(rest) = pos.strip_prefix("messages:") {
        return Hw {
            sessions: 0, // rescan sessions; raw identity is idempotent
            messages: rest.parse().unwrap_or(0),
        };
    }
    if let Some(rest) = pos.strip_prefix("sessions:") {
        return Hw {
            sessions: rest.parse().unwrap_or(0),
            messages: 0,
        };
    }
    if let Ok(n) = pos.parse::<i64>() {
        return Hw {
            sessions: 0,
            messages: n,
        };
    }
    Hw::default()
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
