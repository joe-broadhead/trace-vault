use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, event_id, not_jsonl, raw_envelope, session_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct OpenCodeAdapter;

impl Adapter for OpenCodeAdapter {
    fn name(&self) -> &str {
        "opencode"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "opencode".into(),
            provider: "opencode".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["sqlite_db".into()],
            supports_branches: true,
            supports_subagents: true,
            supports_tool_pairing: false,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["opencode-sqlite-v1".into()],
        }
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        let mut tables = Vec::new();
        {
            let mut stmt =
                conn.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for r in rows {
                tables.push(r?);
            }
        }
        Ok(format!(
            "opencode-sqlite-v1:{}",
            &ContentHash::sha256_bytes(tables.join(",").as_bytes()).hex[..16]
        ))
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
        // Composite high-water cursor — NEVER a terminal "done" state. Mutable DBs grow;
        // every snapshot re-queries each table from its own max rowid (audit re-P0-2).
        // Format: {"session":N,"message":N,"event":N,"part":N}
        let mut hw = parse_hw_cursor(cursor, &conn);
        let fp = self.schema_fingerprint(ctx).ok();
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        // Sessions
        if remaining > 0 && table_exists(&conn, "session") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_id, title, directory, time_created FROM session WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.session, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, parent, title, dir, _tc) = row?;
                hw.session = rowid;
                remaining = remaining.saturating_sub(1);
                let payload = json!({"id":id,"parent_id":parent,"title":title,"directory":dir});
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    format!("session:rowid:{rowid}"),
                    "session",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &id);
                ems.push(emit_session(
                    &raw_id,
                    "opencode",
                    &sid,
                    Some(id),
                    parent.map(|p| session_id(&ctx.installation_id, "opencode", &p)),
                    payload,
                ));
                raws.push(env);
            }
        }

        // Messages
        if remaining > 0 && table_exists(&conn, "message") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, session_id, data, time_created FROM message WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.message, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, sess, data, _) = row?;
                hw.message = rowid;
                remaining = remaining.saturating_sub(1);
                let payload: Value = serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                let bytes = data.into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    format!("message:rowid:{rowid}"),
                    "message",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &sess);
                ems.push(emit_session(
                    &raw_id,
                    "opencode",
                    &sid,
                    Some(sess.clone()),
                    None,
                    json!({}),
                ));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["message", &id]),
                    &sid,
                    Some(rowid),
                    "message",
                    "message",
                    None,
                    hash,
                    payload,
                    None,
                ));
                raws.push(env);
            }
        }

        // Parts (tool/reasoning/usage fragments often live here)
        if remaining > 0 && table_exists(&conn, "part") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, message_id, session_id, data FROM part WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.part, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, msg_id, sess, data) = row?;
                hw.part = rowid;
                remaining = remaining.saturating_sub(1);
                let payload: Value = serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                let mut full = payload;
                if let Value::Object(ref mut m) = full {
                    m.insert("part_id".into(), json!(id));
                    if let Some(mid) = &msg_id {
                        m.insert("message_id".into(), json!(mid));
                    }
                }
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let native = full
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("part")
                    .to_string();
                let sess_key = sess
                    .clone()
                    .or_else(|| msg_id.clone())
                    .unwrap_or_else(|| format!("part-{id}"));
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    format!("part:rowid:{rowid}"),
                    &native,
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(full.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &sess_key);
                if let Some(s) = sess {
                    ems.push(emit_session(
                        &raw_id,
                        "opencode",
                        &sid,
                        Some(s),
                        None,
                        json!({}),
                    ));
                }
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["part", &id]),
                    &sid,
                    Some(rowid),
                    "part",
                    &native,
                    None,
                    hash,
                    full,
                    None,
                ));
                raws.push(env);
            }
        }

        // Events
        if remaining > 0 && table_exists(&conn, "event") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, aggregate_id, seq, type, data FROM event WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.event, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, agg, seq, ty, data) = row?;
                hw.event = rowid;
                remaining = remaining.saturating_sub(1);
                let payload: Value = serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                let mut full = payload;
                if let Value::Object(ref mut m) = full {
                    m.insert("type".into(), json!(ty));
                    m.insert("aggregate_id".into(), json!(agg));
                }
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    format!("event:rowid:{rowid}"),
                    &ty,
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(full.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &agg);
                ems.push(emit_session(
                    &raw_id,
                    "opencode",
                    &sid,
                    Some(agg),
                    None,
                    json!({}),
                ));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["event", &id]),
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

        let new_cursor = SourceCursor {
            position: hw.to_position(),
            generation: cursor.generation,
            content_fingerprint: cursor.content_fingerprint.clone(),
        };
        Ok((raws, ems, new_cursor))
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

#[derive(Debug, Clone, Default)]
struct HwCursor {
    session: i64,
    message: i64,
    part: i64,
    event: i64,
}

impl HwCursor {
    fn to_position(&self) -> String {
        serde_json::json!({
            "session": self.session,
            "message": self.message,
            "part": self.part,
            "event": self.event,
        })
        .to_string()
    }
}

fn max_rowid(conn: &Connection, table: &str) -> i64 {
    if !table_exists(conn, table) {
        return 0;
    }
    conn.query_row(
        &format!("SELECT COALESCE(MAX(rowid), 0) FROM {table}"),
        [],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

/// Parse composite high-water marks. Migrates legacy `stage:offset` / `done:0` cursors:
/// terminal `done` becomes current MAX(rowid) per table so only *new* rows are read.
fn parse_hw_cursor(cursor: &SourceCursor, conn: &Connection) -> HwCursor {
    let pos = cursor.position.as_str();
    if pos.is_empty() || pos == "0" || pos == "{}" {
        return HwCursor::default();
    }
    if let Ok(v) = serde_json::from_str::<Value>(pos) {
        if let Some(obj) = v.as_object() {
            return HwCursor {
                session: obj.get("session").and_then(|x| x.as_i64()).unwrap_or(0),
                message: obj.get("message").and_then(|x| x.as_i64()).unwrap_or(0),
                part: obj.get("part").and_then(|x| x.as_i64()).unwrap_or(0),
                event: obj.get("event").and_then(|x| x.as_i64()).unwrap_or(0),
            };
        }
    }
    // Legacy stage:offset
    let mut parts = pos.splitn(2, ':');
    let stage = parts.next().unwrap_or("session");
    let off = parts.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    if stage == "done" {
        // Was permanently stuck: resume from current maxima so growth is visible.
        return HwCursor {
            session: max_rowid(conn, "session"),
            message: max_rowid(conn, "message"),
            part: max_rowid(conn, "part"),
            event: max_rowid(conn, "event"),
        };
    }
    let mut hw = HwCursor::default();
    match stage {
        "session" => hw.session = off,
        "message" => {
            hw.session = max_rowid(conn, "session");
            hw.message = off;
        }
        "part" => {
            hw.session = max_rowid(conn, "session");
            hw.message = max_rowid(conn, "message");
            hw.part = off;
        }
        "event" => {
            hw.session = max_rowid(conn, "session");
            hw.message = max_rowid(conn, "message");
            hw.part = max_rowid(conn, "part");
            hw.event = off;
        }
        _ => {}
    }
    hw
}
