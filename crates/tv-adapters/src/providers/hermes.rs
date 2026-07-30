use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, not_jsonl, raw_envelope, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::json;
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
        // Never query messages_fts*
        let start: i64 = cursor.position.parse().unwrap_or(0);
        let fp = self.schema_fingerprint(ctx).ok();
        let mut raws = Vec::new();
        let mut ems = Vec::new();

        // First pass sessions if offset 0 and no messages yet — use dual cursor "messages:N"
        let (kind, off) = if cursor.position.starts_with("messages:") {
            (
                "messages",
                cursor
                    .position
                    .trim_start_matches("messages:")
                    .parse()
                    .unwrap_or(0),
            )
        } else if cursor.position.starts_with("sessions:") {
            (
                "sessions",
                cursor
                    .position
                    .trim_start_matches("sessions:")
                    .parse()
                    .unwrap_or(0),
            )
        } else if start == 0 {
            ("sessions", 0)
        } else {
            ("messages", start)
        };

        #[allow(unused_assignments)]
        let mut next = String::new();
        if kind == "sessions" {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_session_id, model, started_at, ended_at, title, cwd, message_count, tool_call_count
                 FROM sessions WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![off, limit as i64], |r| {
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
            let mut last = off;
            for row in rows {
                let (rowid, id, parent, model, started, ended, title, cwd, mc, tc) = row?;
                last = rowid;
                let payload = json!({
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
                    format!("sessions:rowid:{rowid}"),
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
            next = if raws.len() < limit {
                "messages:0".into()
            } else {
                format!("sessions:{last}")
            };
        } else {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, finish_reason, active
                 FROM messages WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![off, limit as i64], |r| {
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
            let mut last = off;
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
                last = rowid;
                let payload = json!({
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
                    format!("messages:rowid:{rowid}"),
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
            next = format!("messages:{last}");
        }

        Ok((
            raws,
            ems,
            SourceCursor {
                position: next,
                generation: cursor.generation,
                content_fingerprint: cursor.content_fingerprint.clone(),
            },
        ))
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
