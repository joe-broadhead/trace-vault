//! Pi Durable storage: `<work>/.harness-relay/pi-durable/sessions/<id>.sqlite`.
//!
//! The file stem is the session id harness-relay stores. The root conversation
//! (lowest row with no `parent.conversationId`) uses that stem. Other
//! conversations keep their own id, as a string or a decimal number, and a
//! fork points at the parent. `owner` is not a parent. Entry `model` content
//! emits tool calls when an item has `type: toolCall` and an `id`.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_if_first, emit_event, emit_session, emit_tool, event_id, message_leading_text,
    open_ro, raw_envelope, rowid_coord, session_id, table_exists, tool_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use std::collections::HashMap;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct PiDurableAdapter;

impl Adapter for PiDurableAdapter {
    fn name(&self) -> &str {
        "pi-durable"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "pi-durable",
            self.parser_version(),
            vec!["sqlite_db".into()],
            true,
            false,
            true,
            16 * 1024 * 1024,
            vec!["pi-durable-sqlite-v1".into()],
        )
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = open_ro(&ctx.read_path)?;
        if !table_exists(&conn, "conversations") || !table_exists(&conn, "entries") {
            return Err(AdapterError::Message(
                "pi-durable database is missing conversations or entries".into(),
            ));
        }
        Ok("pi-durable-sqlite-v1".into())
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
        // The sqlite snapshot's file name is not the harness-relay session id.
        let file_stem = ctx
            .source
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_string();

        let mut convs: Vec<Conv> = Vec::new();
        if table_exists(&conn, "conversations") {
            // The earliest row anchors the file-stem native id. Later batches
            // do not reread every conversation record.
            if hw.conversations > 0 {
                if let Ok((rowid, record)) = conn.query_row(
                    "SELECT rowid, record FROM conversations ORDER BY rowid LIMIT 1",
                    [],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                ) {
                    convs.push(Conv {
                        rowid,
                        record_text: record,
                    });
                }
            }
            let mut stmt = conn.prepare(
                "SELECT rowid, record FROM conversations WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                rusqlite::params![hw.conversations, remaining.max(1) as i64],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )?;
            for row in rows {
                let (rowid, record) = row?;
                if convs.iter().any(|conv| conv.rowid == rowid) {
                    continue;
                }
                convs.push(Conv {
                    rowid,
                    record_text: record,
                });
            }
        }
        let native = native_ids(&convs, &file_stem);

        if remaining > 0 {
            let pending: Vec<usize> = convs
                .iter()
                .enumerate()
                .filter(|(_, c)| c.rowid > hw.conversations)
                .map(|(i, _)| i)
                .collect();
            for idx in pending {
                if remaining == 0 {
                    break;
                }
                let conv = &convs[idx];
                hw.conversations = conv.rowid;
                remaining = remaining.saturating_sub(1);
                let parsed: Result<Value, _> = serde_json::from_str(&conv.record_text);
                let (state, reason, mut value) = match parsed {
                    Ok(v) => (ParseState::Complete, None, v),
                    Err(e) => (
                        ParseState::Quarantined,
                        Some(format!("pi-durable conversation record is not JSON: {e}")),
                        json!({"record": conv.record_text}),
                    ),
                };
                let complete = state == ParseState::Complete;
                let conv_id = json_id(&value, "id").unwrap_or_else(|| "conversation".into());
                let native_id = native.get(&conv_id).cloned().unwrap_or(conv_id.clone());
                let parent_native = pointer_id(&value, "/parent/conversationId")
                    .as_ref()
                    .and_then(|id| native.get(id))
                    .cloned();
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("rowid".into(), json!(conv.rowid));
                }
                let bytes = value.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash,
                    &bytes,
                    rowid_coord("conversations", conv.rowid, ctx.source.generation),
                    "conversation",
                    Some(native_id.clone()),
                    state,
                    reason,
                    Some(value.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                if complete {
                    let sid = session_id(&ctx.installation_id, "pi-durable", &native_id);
                    let parent = parent_native
                        .as_deref()
                        .map(|p| session_id(&ctx.installation_id, "pi-durable", p));
                    let batch = vec![emit_session(
                        &raw_id,
                        "pi-durable",
                        &sid,
                        Some(native_id),
                        parent,
                        value.clone(),
                    )];
                    ems.extend(batch);
                }
                raws.push(env);
            }
        }

        if remaining > 0 && table_exists(&conn, "entries") {
            let mut stmt = conn.prepare(
                "SELECT rowid, conversation_id, record FROM entries WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            )?;
            let rows = stmt.query_map(rusqlite::params![hw.entries, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (rowid, conversation_id, record) = row?;
                hw.entries = rowid;
                remaining = remaining.saturating_sub(1);
                let parsed: Result<Value, _> = serde_json::from_str(&record);
                let (state, reason, mut value) = match parsed {
                    Ok(v) => (ParseState::Complete, None, v),
                    Err(e) => (
                        ParseState::Quarantined,
                        Some(format!("pi-durable entry record is not JSON: {e}")),
                        json!({"record": record}),
                    ),
                };
                let complete = state == ParseState::Complete;
                let entry_id = json_id(&value, "id").unwrap_or_else(|| "entry".into());
                let conv_key = json_id(&value, "conversationId").or_else(|| {
                    convs
                        .iter()
                        .find(|c| c.rowid == conversation_id)
                        .and_then(|c| {
                            serde_json::from_str::<Value>(&c.record_text)
                                .ok()
                                .and_then(|v| json_id(&v, "id"))
                        })
                });
                let native_id = conv_key
                    .as_deref()
                    .and_then(|id| native.get(id))
                    .cloned()
                    .unwrap_or_else(|| file_stem.clone());
                let kind = value
                    .get("kind")
                    .and_then(|x| x.as_str())
                    .unwrap_or("entry")
                    .to_string();
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("rowid".into(), json!(rowid));
                }
                let bytes = value.to_string().into_bytes();
                let hash = ContentHash::sha256_bytes(&bytes);
                let (raw_id, env) = raw_envelope(
                    ctx,
                    hash.clone(),
                    &bytes,
                    rowid_coord("entries", rowid, ctx.source.generation),
                    &kind,
                    Some(entry_id.clone()),
                    state,
                    reason,
                    Some(value.clone()),
                    fp.clone(),
                    self.parser_version(),
                );
                if complete {
                    let sid = session_id(&ctx.installation_id, "pi-durable", &native_id);
                    let eid = event_id(&sid, &["entry", &entry_id]);
                    let mut batch = vec![
                        emit_session(
                            &raw_id,
                            "pi-durable",
                            &sid,
                            Some(native_id),
                            None,
                            json!({}),
                        ),
                        emit_event(
                            &raw_id,
                            &eid,
                            &sid,
                            Some(rowid),
                            &kind,
                            &kind,
                            None,
                            hash,
                            value.clone(),
                            None,
                        ),
                    ];
                    if let Some(models) = value.get("model").and_then(|m| m.as_array()) {
                        for model in models {
                            let items = model.get("content").and_then(|c| c.as_array());
                            if let Some(items) = items {
                                for item in items {
                                    if item.get("type").and_then(|x| x.as_str()) != Some("toolCall")
                                    {
                                        continue;
                                    }
                                    let cid =
                                        item.get("id").and_then(|x| x.as_str()).unwrap_or("call");
                                    let name = item
                                        .get("name")
                                        .and_then(|x| x.as_str())
                                        .map(|s| s.to_string());
                                    batch.push(emit_tool(
                                        &raw_id,
                                        &tool_id(&sid, cid),
                                        &sid,
                                        Some(eid.clone()),
                                        None,
                                        name,
                                        "called",
                                        item.clone(),
                                    ));
                                }
                            }
                            if model.get("role").and_then(|x| x.as_str()) == Some("toolResult") {
                                if let Some(cid) = model.get("toolCallId").and_then(|x| x.as_str())
                                {
                                    batch.push(emit_tool(
                                        &raw_id,
                                        &tool_id(&sid, cid),
                                        &sid,
                                        None,
                                        Some(eid.clone()),
                                        None,
                                        "result",
                                        json!({"toolCallId": cid}),
                                    ));
                                }
                            }
                        }
                    }
                    apply_handoff_if_first(
                        entry_user_text(&value),
                        || first_user_entry(&conn, conversation_id, rowid),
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
                position: json!({"conversations": hw.conversations, "entries": hw.entries})
                    .to_string(),
                generation: cursor.generation,
                content_fingerprint: cursor.content_fingerprint.clone(),
            },
        ))
    }
}

/// Text of a `user` entry's user message.
fn entry_user_text(entry: &Value) -> Option<&str> {
    if entry.get("kind").and_then(|k| k.as_str()) != Some("user") {
        return None;
    }
    let message = entry
        .get("model")?
        .as_array()?
        .iter()
        .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))?;
    message_leading_text(message.get("content")?)
}

/// No earlier entry in the conversation is a user message.
fn first_user_entry(
    conn: &rusqlite::Connection,
    conversation_id: i64,
    rowid: i64,
) -> Result<bool, AdapterError> {
    let mut stmt =
        conn.prepare("SELECT record FROM entries WHERE conversation_id=?1 AND rowid < ?2")?;
    let rows = stmt.query_map(rusqlite::params![conversation_id, rowid], |r| {
        r.get::<_, String>(0)
    })?;
    for row in rows {
        let earlier = serde_json::from_str::<Value>(&row?).ok();
        if earlier.as_ref().and_then(entry_user_text).is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Conv {
    rowid: i64,
    record_text: String,
}

struct Hw {
    conversations: i64,
    entries: i64,
}

fn parse_hw(cursor: &SourceCursor) -> Hw {
    let v: Value = serde_json::from_str(&cursor.position).unwrap_or(Value::Null);
    Hw {
        conversations: v.get("conversations").and_then(|x| x.as_i64()).unwrap_or(0),
        entries: v.get("entries").and_then(|x| x.as_i64()).unwrap_or(0),
    }
}

/// Map a conversation id to the native session id. The root conversation uses
/// the file stem, which is the id harness-relay resumes.
fn native_ids(convs: &[Conv], file_stem: &str) -> HashMap<String, String> {
    let mut parsed: Vec<(i64, String, Option<String>)> = Vec::new();
    for conv in convs {
        let Ok(value) = serde_json::from_str::<Value>(&conv.record_text) else {
            continue;
        };
        let Some(id) = json_id(&value, "id") else {
            continue;
        };
        let parent = pointer_id(&value, "/parent/conversationId");
        parsed.push((conv.rowid, id, parent));
    }
    let root = parsed
        .iter()
        .filter(|(_, _, parent)| parent.is_none())
        .min_by_key(|(rowid, _, _)| *rowid)
        .map(|(_, id, _)| id.clone());
    parsed
        .into_iter()
        .map(|(_, id, _)| {
            let native = if root.as_deref() == Some(id.as_str()) {
                file_stem.to_string()
            } else {
                id.clone()
            };
            (id, native)
        })
        .collect()
}

/// Pi Durable 1.3 stores conversation and entry ids as numbers. Fixtures may
/// still use strings. Both become the decimal or string key.
fn json_id(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(json_scalar_id)
}

fn pointer_id(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer).and_then(json_scalar_id)
}

fn json_scalar_id(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => n
            .as_i64()
            .map(|i| i.to_string())
            .or_else(|| n.as_u64().map(|i| i.to_string())),
        _ => None,
    }
}
