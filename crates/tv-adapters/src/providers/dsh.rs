//! DeepSeek Harness session log (`dsh-session-persistence-jsonl`).
//!
//! Each session is an append-only JSONL file, usually `session.v3.jsonl`
//! inside a session directory. The session id is that directory name. Events
//! are `{type, seq, time, data}`. `tool/call` and `tool/result` pair on
//! `callId` / `message.toolCallId`. Compressed `.jsonl.zstd` frames are not
//! decoded.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, jsonl_base, session_id, tool_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::json;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct DshAdapter;

impl Adapter for DshAdapter {
    fn name(&self) -> &str {
        "dsh"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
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
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let seq = v.get("seq").and_then(|x| x.as_i64());
                let native_id = seq.map(|n| n.to_string());
                let sess_native = session_native(ctx);
                let sid = session_id(&ctx.installation_id, provider, &sess_native);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess_native),
                    None,
                    json!({"source": "dsh"}),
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

/// Directory name holding `session*.jsonl`, otherwise the file stem.
fn session_native(ctx: &AdapterContext) -> String {
    let name = ctx
        .read_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if name.starts_with("session") {
        if let Some(parent) = ctx
            .read_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
        {
            if parent != "storages" && parent != "dsh" && parent != "sessions" {
                return parent.to_string();
            }
        }
    }
    ctx.read_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("src:{}", ctx.source.id))
}
