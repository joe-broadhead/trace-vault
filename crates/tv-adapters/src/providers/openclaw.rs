//! OpenClaw JSONL sessions and its SQLite replay and subagent store.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    apply_handoff_if_first, emit_event, emit_session, event_id, file_session_key, jsonl_base,
    message_leading_text, open_ro, raw_envelope, recall_file_session, remember_file_session,
    rowid_coord, session_id, table_exists, time_cell, typed_message_user_text, with_session_times,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

/// OpenClaw: SQLite gateway/agent state + legacy JSONL session transcripts.
pub struct OpenClawAdapter;

/// Replay row types that carry the user's prompt.
const ACP_USER_TYPES: &str = "'user', 'user_message', 'user_message_chunk'";

/// Text of a user prompt in the ACP replay log: a user row type, or a
/// `message` row whose role is `user`.
fn acp_user_text<'a>(ty: &str, data: &'a Value) -> Option<&'a str> {
    let user_row = matches!(ty, "user" | "user_message" | "user_message_chunk")
        || (ty == "message" && data.get("role").and_then(|r| r.as_str()) == Some("user"));
    if !user_row {
        return None;
    }
    data.get("text")
        .and_then(|t| t.as_str())
        .or_else(|| data.pointer("/content/text").and_then(|t| t.as_str()))
        .or_else(|| data.get("content").and_then(message_leading_text))
        .or(Some(""))
}

impl Adapter for OpenClawAdapter {
    fn name(&self) -> &str {
        "openclaw"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        // subagent_runs are emitted. Tool fields stay on events.
        CapabilityManifest::new(
            "openclaw",
            self.parser_version(),
            vec!["sqlite_db".into(), "jsonl_file".into()],
            true,
            true,
            false,
            16 * 1024 * 1024,
            vec!["openclaw-sqlite-v1".into(), "openclaw-jsonl-v3".into()],
        )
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
            typed_message_user_text,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let native_id = v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string());
                // A session line establishes the id for the rest of this file.
                // Later messages often omit it; without the recall they each
                // become their own session.
                let sk = file_session_key(ctx);
                let explicit = v
                    .get("sessionId")
                    .or_else(|| v.get("session_id"))
                    .or_else(|| v.get("id").filter(|_| ty == "session"))
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty() && *s != "default")
                    .map(|s| s.to_string());
                if let Some(ref s) = explicit {
                    remember_file_session(&sk, s);
                }
                let sess = explicit
                    .or_else(|| recall_file_session(&sk))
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
        // when present. Reading only the first table that exists would never
        // ingest subagent runs from a store that also has replay events.
        let mut hw = parse_openclaw_hw(cursor);
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut remaining = limit;

        if remaining > 0 && table_exists(&conn, "acp_replay_events") {
            // The session start lives on `acp_sessions`. It is read beside the
            // event, not added to the event's stored projection.
            let started_col = if table_exists(&conn, "acp_sessions") {
                "(SELECT s.created_at FROM acp_sessions s WHERE s.id = e.session_id LIMIT 1)"
            } else {
                "NULL"
            };
            let mut stmt = conn.prepare(&format!(
                "SELECT e.rowid, e.session_id, e.seq, e.type, e.payload, {started_col}
                 FROM acp_replay_events e WHERE e.rowid > ?1 ORDER BY e.rowid LIMIT ?2"
            ))?;
            let rows = stmt.query_map(rusqlite::params![hw.acp, remaining as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    time_cell(r.get_ref(5)?),
                ))
            })?;
            for row in rows {
                let (rowid, sess, seq, ty, payload, started) = row?;
                hw.acp = rowid;
                remaining = remaining.saturating_sub(1);
                let data: Value = serde_json::from_str(&payload).unwrap_or(json!({"raw": payload}));
                // Full native row projection including rowid: `verify` checks
                // that SQLite raws keep every native column.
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
                let mut batch = vec![
                    with_session_times(
                        emit_session(
                            &raw_id,
                            "openclaw",
                            &sid,
                            Some(sess.clone()),
                            None,
                            json!({"source":"openclaw-sqlite"}),
                        ),
                        started,
                        None,
                    ),
                    emit_event(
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
                    ),
                ];
                apply_handoff_if_first(
                    acp_user_text(&ty, &data),
                    || {
                        let sql = format!(
                            "SELECT NOT EXISTS (SELECT 1 FROM acp_replay_events
                             WHERE session_id=?1 AND rowid < ?2
                               AND (type IN ({ACP_USER_TYPES})
                                    OR (type='message' AND payload LIKE '%\"role\":\"user\"%')))"
                        );
                        Ok(conn.query_row(&sql, rusqlite::params![sess, rowid], |r| {
                            r.get::<_, bool>(0)
                        })?)
                    },
                    &mut batch,
                );
                ems.extend(batch);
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
                let sid = session_id(&ctx.installation_id, "openclaw", &id);
                let parent_sid = parent
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    .map(|p| session_id(&ctx.installation_id, "openclaw", p));
                let eid = event_id(&sid, &["subagent", &id]);
                let batch = vec![
                    emit_session(
                        &raw_id,
                        "openclaw",
                        &sid,
                        Some(id.clone()),
                        parent_sid,
                        json!({"subagent": id, "status": status}),
                    ),
                    emit_event(
                        &raw_id,
                        &eid,
                        &sid,
                        Some(rowid),
                        "subagent",
                        "subagent_run",
                        None,
                        hash,
                        payload.clone(),
                        None,
                    ),
                ];
                ems.extend(batch);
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
    /// Cursors written by older versions used the key `acp`; it is still
    /// accepted on read.
    fn to_position(&self) -> String {
        json!({"acp_replay": self.acp, "subagent": self.subagent}).to_string()
    }
}

fn parse_openclaw_hw(cursor: &SourceCursor) -> OpenClawHw {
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
    OpenClawHw::default()
}
