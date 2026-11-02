//! Goose session store: `~/.local/share/goose/sessions/sessions.db`.
//!
//! `sessions` and `messages` are the evidence. Recipe JSON is not read.
//! `session_type` is kept on the session payload. There is no parent-session
//! column, so a `sub_agent` row is not a linked child.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_if_first, emit_event, emit_session, emit_tool, event_id, message_leading_text,
    open_ro, raw_envelope, rowid_coord, session_id, table_exists, time_cell, tool_id,
    with_session_times,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::types::ValueRef;
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct GooseAdapter;

impl Adapter for GooseAdapter {
    fn name(&self) -> &str {
        "goose"
    }
    fn parser_version(&self) -> &str {
        "0.2.2"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "goose",
            self.parser_version(),
            vec!["sqlite_db".into()],
            false,
            false,
            true,
            16 * 1024 * 1024,
            vec!["goose-sessions-v1".into()],
        )
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        if !table_exists(&conn, "sessions") || !table_exists(&conn, "messages") {
            return Err(AdapterError::Message(
                "goose database is missing sessions or messages".into(),
            ));
        }
        Ok("goose-sessions-v1".into())
    }
    fn normalize_jsonl(
        &self,
        _ctx: &AdapterContext,
        _line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        Err(crate::providers::common::not_jsonl())
    }
    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let fp = self.schema_fingerprint(ctx).ok();
        let mut hw = parse_hw(cursor);
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        if remaining > 0 && table_exists(&conn, "sessions") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, name, session_type, working_dir, created_at, updated_at, provider_name
                 FROM sessions WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.sessions, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    text_cell(r, 2)?,
                    text_cell(r, 3)?,
                    text_cell(r, 4)?,
                    text_cell(r, 5)?,
                    text_cell(r, 6)?,
                    text_cell(r, 7)?,
                    time_cell(r.get_ref(5)?),
                ))
            })?;
            for row in rows {
                let (
                    rowid,
                    id,
                    name,
                    session_type,
                    working_dir,
                    created,
                    updated,
                    provider,
                    started,
                ) = row?;
                hw.sessions = rowid;
                remaining = remaining.saturating_sub(1);
                let payload = json!({
                    "rowid": rowid,
                    "id": id,
                    "name": name,
                    "session_type": session_type,
                    "working_dir": working_dir,
                    "created_at": created,
                    "updated_at": updated,
                    "provider_name": provider,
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
                let sid = session_id(&ctx.installation_id, "goose", &id);
                // harness-relay resumes `goose run --name=<stored>`. The
                // stream has no session id, so the stored name is the native id.
                // A later message must not overwrite it with the sqlite id.
                let native = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| id.clone());
                let batch = vec![with_session_times(
                    emit_session(&raw_id, "goose", &sid, Some(native), None, payload.clone()),
                    started,
                    None,
                )];
                ems.extend(batch);
                raws.push(env);
            }
        }

        if remaining > 0 && table_exists(&conn, "messages") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, message_id, session_id, role, content_json, created_timestamp
                 FROM messages WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.messages, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    text_cell(r, 2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    text_cell(r, 5)?,
                    r.get::<_, Option<i64>>(6)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, message_id, sess, role, content_json, created) = row?;
                hw.messages = rowid;
                remaining = remaining.saturating_sub(1);
                let content = content_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok());
                let payload = json!({
                    "rowid": rowid,
                    "id": id,
                    "message_id": message_id,
                    "session_id": sess,
                    "role": role,
                    "content": content,
                    "created_timestamp": created,
                });
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let state = if content_json.is_some() && content.is_none() {
                    ParseState::Quarantined
                } else {
                    ParseState::Complete
                };
                let complete = state == ParseState::Complete;
                let reason = if state == ParseState::Quarantined {
                    Some("goose message content_json is not valid JSON".to_string())
                } else {
                    None
                };
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("messages", rowid, ctx.source.generation),
                    "message",
                    Some(id.to_string()),
                    state,
                    reason,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                if complete {
                    let sid = session_id(&ctx.installation_id, "goose", &sess);
                    let eid = event_id(&sid, &["msg", &id.to_string()]);
                    let mut batch = vec![
                        emit_session(&raw_id, "goose", &sid, None, None, json!({})),
                        emit_event(
                            &raw_id,
                            &eid,
                            &sid,
                            Some(rowid),
                            "message",
                            role.as_str(),
                            created.and_then(|n| time_cell(ValueRef::Integer(n))),
                            hash,
                            payload.clone(),
                            None,
                        ),
                    ];
                    if let Some(items) = content.as_ref().and_then(|v| v.as_array()) {
                        for item in items {
                            let kind = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
                            if kind == "toolRequest" || kind == "toolResponse" {
                                let cid = item.get("id").and_then(|x| x.as_str()).unwrap_or("call");
                                let name = item
                                    .pointer("/toolCall/value/name")
                                    .or_else(|| item.pointer("/toolCall/name"))
                                    .and_then(|x| x.as_str())
                                    .map(|s| s.to_string());
                                let status = if kind == "toolRequest" {
                                    "called"
                                } else {
                                    item.pointer("/toolResult/status")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("result")
                                };
                                let (call_event, result_event) = if kind == "toolRequest" {
                                    (Some(eid.clone()), None)
                                } else {
                                    (None, Some(eid.clone()))
                                };
                                batch.push(emit_tool(
                                    &raw_id,
                                    &tool_id(&sid, cid),
                                    &sid,
                                    call_event,
                                    result_event,
                                    name,
                                    status,
                                    item.clone(),
                                ));
                            }
                        }
                    }
                    let user_text = if role == "user" {
                        content.as_ref().and_then(message_leading_text)
                    } else {
                        None
                    };
                    apply_handoff_if_first(
                        user_text,
                        || first_user_message(&conn, &sess, rowid),
                        &mut batch,
                    );
                    ems.extend(batch);
                }
                raws.push(env);
            }
        }

        Ok((
            raws,
            ems,
            SourceCursor {
                position: json!({"sessions": hw.sessions, "messages": hw.messages}).to_string(),
                generation: cursor.generation,
                content_fingerprint: cursor.content_fingerprint.clone(),
            },
        ))
    }
}

struct Hw {
    sessions: i64,
    messages: i64,
}

fn parse_hw(cursor: &SourceCursor) -> Hw {
    let v: Value = serde_json::from_str(&cursor.position).unwrap_or(Value::Null);
    Hw {
        sessions: v.get("sessions").and_then(|x| x.as_i64()).unwrap_or(0),
        messages: v.get("messages").and_then(|x| x.as_i64()).unwrap_or(0),
    }
}

/// No earlier `user` row in the session is a message the user wrote. Goose
/// stores tool responses as `user` rows; those do not count.
fn first_user_message(
    conn: &rusqlite::Connection,
    sess: &str,
    rowid: i64,
) -> Result<bool, AdapterError> {
    let mut stmt = conn.prepare(
        "SELECT content_json FROM messages WHERE session_id=?1 AND role='user' AND rowid < ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![sess, rowid], |r| text_cell(r, 0))?;
    for row in rows {
        let content = row?.and_then(|s| serde_json::from_str::<Value>(&s).ok());
        if content.as_ref().and_then(message_leading_text).is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn text_cell(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(idx)? {
        ValueRef::Null => None,
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Integer(n) => Some(n.to_string()),
        ValueRef::Real(n) => Some(n.to_string()),
        ValueRef::Blob(_) => None,
    })
}
