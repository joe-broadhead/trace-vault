//! DeepSeek Harness session log (`dsh-session-persistence-jsonl`), format v4.
//!
//! The authoritative file in a session directory is the highest canonical
//! generation (`session.jsonl` or `session.vN.jsonl`, plus `.zstd`). The
//! ingest pipeline decodes concatenated checksummed zstd frames before this
//! adapter sees lines. The native session id is the header `id` when the
//! first line is `type: session`. Otherwise it is the parent directory name.
//! Events are `{type, seq, time, data}`. `tool/call` and `tool/result` pair
//! on `callId` / `message.toolCallId`.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, file_session_key, jsonl_base,
    message_leading_text, recall_file_session, remember_file_session, session_id, tool_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct DshAdapter;

/// Text of a `user/message` event whose message role is `user`.
fn dsh_user_text(v: &Value) -> Option<&str> {
    if v.get("type").and_then(|t| t.as_str()) != Some("user/message") {
        return None;
    }
    let message = v.pointer("/data/message")?;
    if message
        .get("role")
        .and_then(|r| r.as_str())
        .is_some_and(|role| role != "user")
    {
        return None;
    }
    message_leading_text(message.get("content")?)
}

impl Adapter for DshAdapter {
    fn name(&self) -> &str {
        "dsh"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "dsh",
            self.parser_version(),
            vec!["jsonl_file".into()],
            false,
            false,
            true,
            16 * 1024 * 1024,
            vec!["dsh-session-jsonl-v3".into()],
        )
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("dsh-session-jsonl-v3".into())
    }
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        jsonl_base(
            ctx,
            line,
            "dsh",
            "dsh-session-jsonl-v3",
            self.parser_version(),
            dsh_user_text,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let seq = v.get("seq").and_then(|x| x.as_i64());
                let native_id = seq.map(|n| n.to_string());
                let sk = file_session_key(ctx);
                if ty == "session" {
                    if let Some(id) = v
                        .get("id")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        remember_file_session(&sk, id);
                    }
                }
                let sess_native =
                    recall_file_session(&sk).unwrap_or_else(|| directory_session(ctx));
                let sid = session_id(&ctx.installation_id, provider, &sess_native);
                let meta = if ty == "session" {
                    v.clone()
                } else {
                    json!({"source": "dsh"})
                };
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess_native),
                    None,
                    meta,
                )];
                let eid = event_id(&sid, &[&ty, native_id.as_deref().unwrap_or(hash)]);
                let occurred = v
                    .get("time")
                    .and_then(|x| x.as_i64())
                    .map(|n| n.to_string());
                let event_type = if ty.ends_with("/message") {
                    "message"
                } else if ty == "tool/call" {
                    "tool_call"
                } else if ty == "tool/result" {
                    "tool_result"
                } else {
                    ty.as_str()
                };
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    seq,
                    event_type,
                    &ty,
                    occurred,
                    ContentHash {
                        algo: HashAlgo::Sha256,
                        hex: hash.to_string(),
                    },
                    v.clone(),
                    None,
                ));
                let data = v.get("data");
                if ty == "tool/call" {
                    let cid = data
                        .and_then(|d| d.get("callId"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("call");
                    let name = data
                        .and_then(|d| d.get("name"))
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string());
                    emissions.push(emit_tool(
                        "",
                        &tool_id(&sid, cid),
                        &sid,
                        Some(eid.clone()),
                        None,
                        name,
                        "called",
                        data.cloned().unwrap_or_else(|| json!({})),
                    ));
                }
                if ty == "tool/result" {
                    if let Some(cid) = data
                        .and_then(|d| d.pointer("/message/toolCallId"))
                        .and_then(|x| x.as_str())
                    {
                        emissions.push(emit_tool(
                            "",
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
                let state = if ty == "unknown" {
                    ParseState::Unknown
                } else {
                    ParseState::Complete
                };
                (ty, state, None, native_id, emissions)
            },
        )
    }
    fn read_sqlite_batch(
        &self,
        _ctx: &AdapterContext,
        cursor: &SourceCursor,
        _limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        Ok(crate::providers::common::empty_sqlite(cursor))
    }
}

/// Directory name holding the log. Uses the source path, not a decoded snapshot.
fn directory_session(ctx: &AdapterContext) -> String {
    let name = ctx
        .source
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if name.starts_with("session") {
        if let Some(parent) = ctx
            .source
            .path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
        {
            if parent != "storages"
                && parent != "dsh"
                && parent != "sessions"
                && parent != "snapshots"
            {
                return parent.to_string();
            }
        }
    }
    ctx.source
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("src:{}", ctx.source.id))
}
