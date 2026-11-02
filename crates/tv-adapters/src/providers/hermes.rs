//! Hermes SQLite state database.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_if_first, emit_event, emit_session, event_id, not_jsonl, open_ro, raw_envelope,
    rowid_coord, session_id, table_exists, unix_time_string, with_session_times,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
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
        "0.2.2"
    }
    fn capabilities(&self) -> CapabilityManifest {
        // parent_session_id is the session parent. Messages keep tool fields
        // on the event payload. There is no subagent table and no tool row.
        CapabilityManifest::new(
            "hermes",
            self.parser_version(),
            vec!["sqlite_db".into()],
            true,
            false,
            false,
            16 * 1024 * 1024,
            vec!["hermes-state-v1".into()],
        )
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
        // Composite HWM: always revisit sessions AND messages. A cursor over
        // messages alone would never see a new session that has no messages.
        let mut hw = parse_hw(cursor);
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
                    cell_string(r, 4)?,
                    cell_string(r, 5)?,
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
                // Full native row projection including rowid, so the raw record
                // keeps every native column.
                let times = (started.clone(), ended.clone());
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
                ems.push(with_session_times(
                    emit_session(
                        &raw_id,
                        "hermes",
                        &sid,
                        Some(id),
                        parent.map(|p| session_id(&ctx.installation_id, "hermes", &p)),
                        payload,
                    ),
                    times.0,
                    times.1,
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
                    cell_string(r, 8)?,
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
                    Some(sess.clone()),
                    None,
                    json!({}),
                ));
                let user_text = (role == "user").then(|| content.as_deref().unwrap_or(""));
                apply_handoff_if_first(
                    user_text,
                    || {
                        Ok(conn.query_row(
                            "SELECT NOT EXISTS (SELECT 1 FROM messages
                             WHERE session_id=?1 AND role='user' AND rowid < ?2)",
                            rusqlite::params![sess, rowid],
                            |r| r.get::<_, bool>(0),
                        )?)
                    },
                    &mut ems,
                );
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

fn parse_hw(cursor: &SourceCursor) -> Hw {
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

/// TEXT fixtures and REAL live clocks both become strings. Unix seconds and
/// milliseconds become RFC3339; any other real stays a decimal.
fn cell_string(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(idx)? {
        rusqlite::types::ValueRef::Null => None,
        rusqlite::types::ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        rusqlite::types::ValueRef::Integer(n) => {
            Some(unix_if_clock(n as f64).unwrap_or_else(|| n.to_string()))
        }
        rusqlite::types::ValueRef::Real(n) => Some(unix_if_clock(n).unwrap_or_else(|| {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", n as i64)
            } else {
                format!("{n}")
            }
        })),
        rusqlite::types::ValueRef::Blob(_) => None,
    })
}

fn unix_if_clock(n: f64) -> Option<String> {
    let secs = if (1.0e12..1.0e14).contains(&n) {
        (n / 1000.0) as i64
    } else if (1.0e9..1.0e12).contains(&n) {
        n as i64
    } else {
        return None;
    };
    Some(unix_time_string(secs))
}
