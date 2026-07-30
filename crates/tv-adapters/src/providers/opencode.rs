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
        // Cursor format: stage:offset where stage in session|message|part|event
        let (stage, offset) = parse_stage_cursor(cursor);
        let fp = self.schema_fingerprint(ctx).ok();
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut next_stage = stage.clone();
        let mut next_offset = offset;

        match stage.as_str() {
            "session" if table_exists(&conn, "session") => {
                let mut stmt = conn.prepare(
                    "SELECT rowid, id, parent_id, title, directory, time_created FROM session WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
                )?;
                let rows = stmt.query_map(rusqlite::params![offset, limit as i64], |r| {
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
                    next_offset = rowid;
                    let payload = json!({"id":id,"parent_id":parent,"title":title,"directory":dir});
                    let bytes = payload.to_string().into_bytes();
                    let hash = ContentHash::sha256_bytes(&bytes);
                    let coord = format!("session:rowid:{rowid}");
                    let (raw_id, env) = raw_envelope(
                        ctx,
                        hash.clone(),
                        &bytes,
                        coord,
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
                if raws.len() < limit {
                    next_stage = "message".into();
                    next_offset = 0;
                }
            }
            "message" if table_exists(&conn, "message") => {
                let mut stmt = conn.prepare(
                    "SELECT rowid, id, session_id, data, time_created FROM message WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
                )?;
                let rows = stmt.query_map(rusqlite::params![offset, limit as i64], |r| {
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
                    next_offset = rowid;
                    let payload: Value =
                        serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                    let bytes = data.into_bytes();
                    let hash = ContentHash::sha256_bytes(&bytes);
                    let coord = format!("message:rowid:{rowid}");
                    let (raw_id, env) = raw_envelope(
                        ctx,
                        hash.clone(),
                        &bytes,
                        coord,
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
                    let eid = event_id(&sid, &["message", &id]);
                    ems.push(emit_event(
                        &raw_id,
                        &eid,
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
                if raws.len() < limit {
                    next_stage = "event".into();
                    next_offset = 0;
                }
            }
            "event" if table_exists(&conn, "event") => {
                let mut stmt = conn.prepare(
                    "SELECT rowid, id, aggregate_id, seq, type, data FROM event WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
                )?;
                let rows = stmt.query_map(rusqlite::params![offset, limit as i64], |r| {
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
                    next_offset = rowid;
                    let payload: Value =
                        serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                    let mut full = payload;
                    if let Value::Object(ref mut m) = full {
                        m.insert("type".into(), json!(ty));
                        m.insert("aggregate_id".into(), json!(agg));
                    }
                    let bytes = full.to_string().into_bytes();
                    let hash = ContentHash::sha256_bytes(&bytes);
                    let coord = format!("event:rowid:{rowid}");
                    let (raw_id, env) = raw_envelope(
                        ctx,
                        hash.clone(),
                        &bytes,
                        coord,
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
                if raws.len() < limit {
                    next_stage = "done".into();
                    next_offset = 0;
                }
            }
            _ => {
                next_stage = "done".into();
            }
        }

        let new_cursor = SourceCursor {
            position: format!("{next_stage}:{next_offset}"),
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

fn parse_stage_cursor(cursor: &SourceCursor) -> (String, i64) {
    if cursor.position.is_empty() || cursor.position == "0" {
        return ("session".into(), 0);
    }
    let mut parts = cursor.position.splitn(2, ':');
    let stage = parts.next().unwrap_or("session").to_string();
    let off = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if stage == "done" {
        ("done".into(), 0)
    } else {
        (stage, off)
    }
}
