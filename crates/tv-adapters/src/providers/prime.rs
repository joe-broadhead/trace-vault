//! Prime agent sessions: `~/.prime/agent/sessions/*.jsonl`.
//!
//! A `session` line names the session. Later lines are events in that file.
//! `parentId` is the previous event, not another session. Tool calls live on
//! `message.content[]` (`type: toolCall`). Tool results use `message.toolCallId`.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, file_session_key, jsonl_base,
    recall_file_session, remember_file_session, session_id, tool_id, typed_message_user_text,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::json;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct PrimeAdapter;

impl Adapter for PrimeAdapter {
    fn name(&self) -> &str {
        "prime"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "prime",
            self.parser_version(),
            vec!["jsonl_file".into()],
            true,
            false,
            true,
            16 * 1024 * 1024,
            vec!["prime-jsonl-v1".into()],
        )
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("prime-jsonl-v1".into())
    }
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        jsonl_base(
            ctx,
            line,
            "prime",
            "prime-jsonl-v1",
            self.parser_version(),
            typed_message_user_text,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let native_id = v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string());
                let sk = file_session_key(ctx);
                if ty == "session" {
                    if let Some(id) = native_id.as_deref().filter(|s| !s.is_empty()) {
                        remember_file_session(&sk, id);
                    }
                }
                let sess_native = recall_file_session(&sk)
                    .or_else(|| file_stem(ctx))
                    .unwrap_or_else(|| format!("src:{}", ctx.source.id));
                let sid = session_id(&ctx.installation_id, provider, &sess_native);
                let meta = if ty == "session" {
                    v.clone()
                } else {
                    json!({"source": "prime"})
                };
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess_native),
                    None,
                    meta,
                )];
                let parent = v
                    .get("parentId")
                    .and_then(|x| x.as_str())
                    .map(|s| event_id(&sid, &["native", s]));
                let eid = event_id(&sid, &["native", native_id.as_deref().unwrap_or(hash)]);
                let occurred = v
                    .get("timestamp")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let event_type = if ty == "session" {
                    "session_start"
                } else {
                    ty.as_str()
                };
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    None,
                    event_type,
                    &ty,
                    occurred,
                    ContentHash {
                        algo: HashAlgo::Sha256,
                        hex: hash.to_string(),
                    },
                    v.clone(),
                    parent,
                ));
                if let Some(message) = v.get("message") {
                    if let Some(items) = message.get("content").and_then(|c| c.as_array()) {
                        for item in items {
                            if item.get("type").and_then(|x| x.as_str()) != Some("toolCall") {
                                continue;
                            }
                            let cid = item.get("id").and_then(|x| x.as_str()).unwrap_or("call");
                            let name = item
                                .get("name")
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
                                item.clone(),
                            ));
                        }
                    }
                    if message.get("role").and_then(|x| x.as_str()) == Some("toolResult") {
                        if let Some(cid) = message.get("toolCallId").and_then(|x| x.as_str()) {
                            let name = message
                                .get("toolName")
                                .and_then(|x| x.as_str())
                                .map(|s| s.to_string());
                            let status = message
                                .pointer("/details/status")
                                .and_then(|x| x.as_str())
                                .unwrap_or("result");
                            emissions.push(emit_tool(
                                "",
                                &tool_id(&sid, cid),
                                &sid,
                                None,
                                Some(eid.clone()),
                                name.clone(),
                                status,
                                json!({
                                    "toolCallId": cid,
                                    "toolName": name,
                                    "isError": message.get("isError"),
                                    "status": status,
                                }),
                            ));
                        }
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

fn file_stem(ctx: &AdapterContext) -> Option<String> {
    ctx.read_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}
