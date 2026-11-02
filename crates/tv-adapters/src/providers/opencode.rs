use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_if_first, emit_event, emit_session, event_id, message_leading_text, not_jsonl,
    open_ro, raw_envelope, rowid_coord, session_id, table_exists, unix_millis_string,
    with_session_times,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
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
        "0.2.2"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "opencode",
            self.parser_version(),
            vec!["sqlite_db".into()],
            true,
            false,
            false,
            16 * 1024 * 1024,
            vec!["opencode-sqlite-v1".into()],
        )
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        crate::providers::common::table_set_fingerprint(&conn, "opencode-sqlite-v1")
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
        // every snapshot re-queries each table from its own max rowid.
        // Format: {"session":N,"message":N,"event":N,"part":N}
        let mut hw = parse_hw_cursor(cursor);
        let fp = self.schema_fingerprint(ctx).ok();
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        // Sessions — preserve the complete native row projection, so the raw
        // record keeps every native column.
        if remaining > 0 && table_exists(&conn, "session") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_id, title, directory, time_created,
                        time_updated, version, share_url, revert
                 FROM session WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            );
            // Fall back to minimal columns when schema is older.
            let use_full = stmt.is_ok();
            if !use_full {
                stmt = conn.prepare(
                    "SELECT rowid, id, parent_id, title, directory, time_created FROM session WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
                );
            }
            let mut stmt = stmt?;
            let rows = stmt.query_map(rusqlite::params![hw.session, remaining as i64], |r| {
                if use_full {
                    Ok(json!({
                        "rowid": r.get::<_, i64>(0)?,
                        "id": r.get::<_, String>(1)?,
                        "parent_id": r.get::<_, Option<String>>(2)?,
                        "title": r.get::<_, Option<String>>(3)?,
                        "directory": r.get::<_, Option<String>>(4)?,
                        "time_created": r.get::<_, Option<i64>>(5)?,
                        "time_updated": r.get::<_, Option<i64>>(6)?,
                        "version": r.get::<_, Option<String>>(7)?,
                        "share_url": r.get::<_, Option<String>>(8)?,
                        "revert": r.get::<_, Option<String>>(9)?,
                    }))
                } else {
                    Ok(json!({
                        "rowid": r.get::<_, i64>(0)?,
                        "id": r.get::<_, String>(1)?,
                        "parent_id": r.get::<_, Option<String>>(2)?,
                        "title": r.get::<_, Option<String>>(3)?,
                        "directory": r.get::<_, Option<String>>(4)?,
                        "time_created": r.get::<_, Option<i64>>(5)?,
                    }))
                }
            })?;
            for row in rows {
                let payload = row?;
                let rowid = payload.get("rowid").and_then(|x| x.as_i64()).unwrap_or(0);
                let id = payload
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let parent = payload
                    .get("parent_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                hw.session = rowid;
                remaining = remaining.saturating_sub(1);
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("session", rowid, ctx.source.generation),
                    "session",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &id);
                let started = millis_field(&payload, "time_created");
                ems.push(with_session_times(
                    emit_session(
                        &raw_id,
                        "opencode",
                        &sid,
                        Some(id),
                        parent.map(|p| session_id(&ctx.installation_id, "opencode", &p)),
                        payload,
                    ),
                    started,
                    None,
                ));
                raws.push(env);
            }
        }

        // Messages — raw `data` column is the complete native message blob.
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
                let (rowid, id, sess, data, time_created) = row?;
                hw.message = rowid;
                remaining = remaining.saturating_sub(1);
                let inner: Value = serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                // Preserve full native row: table columns + parsed data.
                let payload = json!({
                    "rowid": rowid,
                    "id": id,
                    "session_id": sess,
                    "time_created": time_created,
                    "data": inner,
                });
                let bytes = serde_json::to_vec(&payload).unwrap_or_else(|_| data.into_bytes());
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("message", rowid, ctx.source.generation),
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
                apply_handoff_if_first(
                    v1_user_text(&inner),
                    || first_v1_user_message(&conn, &sess, rowid),
                    &mut ems,
                );
                // Event payload prefers the native data blob for usage derivation.
                let event_payload = payload.get("data").cloned().unwrap_or(payload.clone());
                let occurred = time_created
                    .map(unix_millis_string)
                    .or_else(|| millis_at(&event_payload, "/time/created"));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["message", &id]),
                    &sid,
                    Some(rowid),
                    "message",
                    "message",
                    occurred,
                    hash,
                    event_payload,
                    None,
                ));
                raws.push(env);
            }
        }

        // Parts — resolve session through message_id when part.session_id is null:
        // OpenCode associates a part with its session through its message.
        if remaining > 0 && table_exists(&conn, "part") {
            // `time_created` orders a part. It is read beside the row, not
            // added to the stored projection, so evidence already sealed under
            // this projection keeps its hash.
            let part_time = if has_column(&conn, "part", "time_created") {
                "p.time_created"
            } else {
                "NULL"
            };
            let mut stmt = conn.prepare(&format!(
                "SELECT p.rowid, p.id, p.message_id, p.session_id, p.data,
                        (SELECT m.session_id FROM message m WHERE m.id = p.message_id LIMIT 1),
                        {part_time}
                 FROM part p WHERE p.rowid > ?1 ORDER BY p.rowid LIMIT ?2"
            ));
            let joined = stmt.is_ok();
            if !joined {
                stmt = conn.prepare(&format!(
                    "SELECT p.rowid, p.id, p.message_id, p.session_id, p.data, NULL, {part_time}
                     FROM part p WHERE p.rowid > ?1 ORDER BY p.rowid LIMIT ?2"
                ));
            }
            let mut stmt = stmt?;
            let rows = stmt.query_map(rusqlite::params![hw.part, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                ))
            })?;
            for row in rows {
                let (rowid, id, msg_id, sess, data, msg_sess, part_created) = row?;
                hw.part = rowid;
                remaining = remaining.saturating_sub(1);
                let payload: Value = serde_json::from_str(&data).unwrap_or(json!({"raw": data}));
                let mut full = payload;
                if let Value::Object(ref mut m) = full {
                    m.insert("part_id".into(), json!(id));
                    m.insert("rowid".into(), json!(rowid));
                    if let Some(mid) = &msg_id {
                        m.insert("message_id".into(), json!(mid));
                    }
                    if let Some(s) = sess.as_ref().or(msg_sess.as_ref()) {
                        m.insert("session_id".into(), json!(s));
                    }
                }
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let native = full
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("part")
                    .to_string();
                // Unresolved session: keep raw losslessly but do not emit a canonical
                // event. An orphan part must neither fail the batch on a foreign
                // key nor invent a session.
                let resolved_sess = sess.clone().or(msg_sess.clone());
                if resolved_sess.is_none() {
                    let (_raw_id, env) = raw_envelope(
                        ctx,
                        hash,
                        &bytes,
                        rowid_coord("part", rowid, ctx.source.generation),
                        &native,
                        Some(id.clone()),
                        ParseState::Quarantined,
                        Some(format!(
                            "opencode part {id}: no session_id and message_id unresolved"
                        )),
                        Some(full),
                        fp.clone(),
                        self.parser_version(),
                    );
                    raws.push(env);
                    continue;
                }
                let sess_key = resolved_sess.clone().unwrap();
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("part", rowid, ctx.source.generation),
                    &native,
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(full.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &sess_key);
                ems.push(emit_session(
                    &raw_id,
                    "opencode",
                    &sid,
                    resolved_sess,
                    None,
                    json!({}),
                ));
                apply_handoff_if_first(
                    part_user_text(&full),
                    || part_opens_first_user_message(&conn, msg_id.as_deref(), rowid),
                    &mut ems,
                );
                let occurred = part_created
                    .map(unix_millis_string)
                    .or_else(|| millis_at(&full, "/time/start"));
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["part", &id]),
                    &sid,
                    Some(rowid),
                    "part",
                    &native,
                    occurred,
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
                // Full native row projection including rowid: `verify` checks
                // that SQLite raws keep every native column.
                let full = json!({
                    "rowid": rowid,
                    "id": id,
                    "aggregate_id": agg,
                    "seq": seq,
                    "type": ty,
                    "data": payload,
                });
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("event", rowid, ctx.source.generation),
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

        // OpenCode 2 writes `session_v2` and `session_message` into the same
        // file. A harness-relay bot database often has only those tables.
        // Read them so that session is an origin for a context pack. Extra
        // columns on the live table are ignored.
        if remaining > 0 && table_exists(&conn, "session_v2") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, parent_id, fork_session_id, directory, title,
                        time_created, time_updated, version, model
                 FROM session_v2 WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.session_v2, remaining as i64], |r| {
                Ok(json!({
                    "rowid": r.get::<_, i64>(0)?,
                    "id": r.get::<_, String>(1)?,
                    "parent_id": r.get::<_, Option<String>>(2)?,
                    "fork_session_id": r.get::<_, Option<String>>(3)?,
                    "directory": r.get::<_, Option<String>>(4)?,
                    "title": r.get::<_, Option<String>>(5)?,
                    "time_created": r.get::<_, Option<i64>>(6)?,
                    "time_updated": r.get::<_, Option<i64>>(7)?,
                    "version": r.get::<_, Option<String>>(8)?,
                    "model": r.get::<_, Option<String>>(9)?,
                }))
            })?;
            for row in rows {
                let payload = row?;
                let rowid = payload.get("rowid").and_then(|x| x.as_i64()).unwrap_or(0);
                let id = payload
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                hw.session_v2 = rowid;
                remaining = remaining.saturating_sub(1);
                let bytes = payload.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("session_v2", rowid, ctx.source.generation),
                    "session_v2",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(payload.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                let sid = session_id(&ctx.installation_id, "opencode", &id);
                let parent = payload
                    .get("parent_id")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|p| session_id(&ctx.installation_id, "opencode", p));
                let started = millis_field(&payload, "time_created");
                ems.push(with_session_times(
                    emit_session(
                        &raw_id,
                        "opencode",
                        &sid,
                        Some(id),
                        parent,
                        json!({ "schema": "opencode-v2" }),
                    ),
                    started,
                    None,
                ));
                raws.push(env);
            }
        }

        if remaining > 0 && table_exists(&conn, "session_message") {
            let mut stmt = conn.prepare(
                "SELECT rowid, id, session_id, type, seq, time_created, time_updated, data
                 FROM session_message WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                rusqlite::params![hw.session_message, remaining as i64],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                },
            )?;
            for row in rows {
                let (rowid, id, sess, ty, seq, tc, tu, data_s) = row?;
                hw.session_message = rowid;
                remaining = remaining.saturating_sub(1);
                let data: Value = serde_json::from_str(&data_s).unwrap_or(json!({ "raw": data_s }));
                let full = json!({
                    "rowid": rowid,
                    "id": id,
                    "session_id": sess,
                    "type": ty,
                    "seq": seq,
                    "time_created": tc,
                    "time_updated": tu,
                    "data": data,
                });
                let bytes = full.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("session_message", rowid, ctx.source.generation),
                    "session_message",
                    Some(id.clone()),
                    ParseState::Complete,
                    None,
                    Some(full.clone()),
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
                    json!({ "schema": "opencode-v2" }),
                ));
                // Emit the message's own `data` as the event payload (so role and
                // text extraction work); the full native row is preserved in the
                // raw envelope.
                ems.push(emit_event(
                    &raw_id,
                    &event_id(&sid, &["v2", &id]),
                    &sid,
                    seq,
                    "message",
                    &ty,
                    tc.map(unix_millis_string),
                    hash,
                    data,
                    None,
                ));
                let user_text = if ty == "user" {
                    full.pointer("/data/text")
                        .and_then(|t| t.as_str())
                        .or_else(|| full.pointer("/data/content").and_then(message_leading_text))
                } else {
                    None
                };
                apply_handoff_if_first(
                    user_text,
                    || {
                        Ok(conn.query_row(
                            "SELECT NOT EXISTS (SELECT 1 FROM session_message
                             WHERE session_id=?1 AND type='user' AND rowid < ?2)",
                            rusqlite::params![sess, rowid],
                            |r| r.get::<_, bool>(0),
                        )?)
                    },
                    &mut ems,
                );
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

/// OpenCode stores times as unix milliseconds.
fn millis_field(row: &Value, column: &str) -> Option<String> {
    row.get(column)
        .and_then(|x| x.as_i64())
        .map(unix_millis_string)
}

/// A unix-millisecond time inside a native `data` blob, e.g. `/time/created`.
fn millis_at(data: &Value, pointer: &str) -> Option<String> {
    data.pointer(pointer)
        .and_then(|x| x.as_i64())
        .map(unix_millis_string)
}

fn has_column(conn: &rusqlite::Connection, table: &str, column: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
        [table, column],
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
    /// OpenCode 2 tables, present in the same file.
    session_v2: i64,
    session_message: i64,
}

impl HwCursor {
    fn to_position(&self) -> String {
        serde_json::json!({
            "session": self.session,
            "message": self.message,
            "part": self.part,
            "event": self.event,
            "session_v2": self.session_v2,
            "session_message": self.session_message,
        })
        .to_string()
    }
}

/// Parse composite high-water marks.
///
/// **Safe legacy migration:** never set a table HWM to the *current
/// source* MAX(rowid) when that table was not proven consumed. Terminal `done` and
/// unproven tables reset to 0 and rely on idempotent raw identity (re-scan, skip
/// previously_seen). Setting HWM to current max would permanently skip backlog
/// rows that the old `done` cursor never ingested.
fn parse_hw_cursor(cursor: &SourceCursor) -> HwCursor {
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
                session_v2: obj.get("session_v2").and_then(|x| x.as_i64()).unwrap_or(0),
                session_message: obj
                    .get("session_message")
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0),
            };
        }
    }
    // Legacy stage:offset — only trust the named stage's offset; other tables rescan from 0.
    let mut parts = pos.splitn(2, ':');
    let stage = parts.next().unwrap_or("session");
    let off = parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    if stage == "done" {
        // Full rescan; previously_seen raw coordinates make this safe.
        return HwCursor::default();
    }
    let mut hw = HwCursor::default();
    match stage {
        "session" => hw.session = off,
        "message" => hw.message = off,
        "part" => hw.part = off,
        "event" => hw.event = off,
        _ => {}
    }
    hw
}

/// Text of a v1 `user` message whose data carries its content.
fn v1_user_text(data: &Value) -> Option<&str> {
    if data.get("role").and_then(|r| r.as_str()) != Some("user") {
        return None;
    }
    message_leading_text(data.get("content")?)
}

/// Text of a typed text part. A synthetic part is OpenCode's, not the user's.
fn part_user_text(part: &Value) -> Option<&str> {
    if part.get("type").and_then(|t| t.as_str()) != Some("text")
        || part.get("synthetic").and_then(|s| s.as_bool()) == Some(true)
    {
        return None;
    }
    part.get("text").and_then(|t| t.as_str())
}

/// No earlier v1 message in the session has the `user` role.
fn first_v1_user_message(
    conn: &rusqlite::Connection,
    sess: &str,
    rowid: i64,
) -> Result<bool, AdapterError> {
    let mut stmt = conn.prepare("SELECT data FROM message WHERE session_id=?1 AND rowid < ?2")?;
    let rows = stmt.query_map(rusqlite::params![sess, rowid], |r| r.get::<_, String>(0))?;
    for row in rows {
        let data = row?;
        let data = serde_json::from_str::<Value>(&data).unwrap_or(Value::Null);
        if data.get("role").and_then(|r| r.as_str()) == Some("user") {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The part is the first part of a `user` message, and that message is its
/// session's first `user` message.
fn part_opens_first_user_message(
    conn: &rusqlite::Connection,
    msg_id: Option<&str>,
    part_rowid: i64,
) -> Result<bool, AdapterError> {
    let Some(msg_id) = msg_id else {
        return Ok(false);
    };
    let (msg_rowid, sess, data): (i64, String, String) = conn.query_row(
        "SELECT rowid, session_id, data FROM message WHERE id=?1",
        [msg_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let data = serde_json::from_str::<Value>(&data).unwrap_or(Value::Null);
    if data.get("role").and_then(|r| r.as_str()) != Some("user") {
        return Ok(false);
    }
    let first_part: i64 = conn.query_row(
        "SELECT MIN(rowid) FROM part WHERE message_id=?1",
        [msg_id],
        |r| r.get(0),
    )?;
    if first_part != part_rowid {
        return Ok(false);
    }
    first_v1_user_message(conn, &sess, msg_rowid)
}
