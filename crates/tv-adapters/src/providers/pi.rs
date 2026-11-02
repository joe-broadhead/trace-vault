//! Pi JSONL sessions (`~/.pi/agent/sessions`).

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, file_session_key, jsonl_base,
    recall_file_session, remember_file_session, session_id, tool_id, typed_message_user_text,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::json;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct PiAdapter;

impl Adapter for PiAdapter {
    fn name(&self) -> &str {
        "pi"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "pi",
            self.parser_version(),
            vec!["jsonl_file".into()],
            true,
            false,
            true,
            16 * 1024 * 1024,
            vec!["pi-jsonl-v3".into()],
        )
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("pi-jsonl-v3".into())
    }
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        let parser = self.parser_version();
        jsonl_base(
            ctx,
            line,
            "pi",
            "pi-jsonl-v3",
            parser,
            typed_message_user_text,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let native_id = v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string());
                // Stateful file session context: prefer explicit
                // sessionId / session-row id, else last session established in
                // this file, else path folder, else source-scoped fallback.
                let sk = file_session_key(ctx);
                let explicit = v
                    .get("sessionId")
                    .or_else(|| v.get("id").filter(|_| ty == "session"))
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty() && *s != "default")
                    .map(|s| s.to_string());
                if let Some(ref s) = explicit {
                    remember_file_session(&sk, s);
                }
                let sess_native = explicit
                    .or_else(|| recall_file_session(&sk))
                    .or_else(|| {
                        ctx.read_path
                            .parent()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .filter(|n| n.len() >= 4)
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_else(|| format!("src:{}", ctx.source.id));
                let sid = session_id(&ctx.installation_id, provider, &sess_native);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess_native.clone()),
                    None,
                    json!({"source":"pi"}),
                )];
                // Parent events must be resolved in the same session; if parent
                // was emitted under another id, prefer native id within this session.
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
                let state = if ty.starts_with("unknown") {
                    ParseState::Unknown
                } else {
                    ParseState::Complete
                };
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    None,
                    event_type,
                    &ty,
                    occurred,
                    tv_domain::hash::ContentHash {
                        algo: tv_domain::hash::HashAlgo::Sha256,
                        hex: hash.to_string(),
                    },
                    v.clone(),
                    parent,
                ));
                // When `message` is present, only that shape is a tool.
                push_pi_tools(v, &mut emissions, &sid, &eid);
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

fn push_pi_tools(
    v: &serde_json::Value,
    emissions: &mut Vec<CanonicalEmission>,
    sid: &str,
    eid: &str,
) {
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
                    &tool_id(sid, cid),
                    sid,
                    Some(eid.to_string()),
                    None,
                    name,
                    "called",
                    item.clone(),
                ));
            }
        }
        if message.get("role").and_then(|x| x.as_str()) == Some("toolResult") {
            if let Some(cid) = message.get("toolCallId").and_then(|x| x.as_str()) {
                emissions.push(emit_tool(
                    "",
                    &tool_id(sid, cid),
                    sid,
                    None,
                    Some(eid.to_string()),
                    None,
                    "result",
                    json!({"toolCallId": cid}),
                ));
            }
        }
        return;
    }
    if let Some(calls) = v.get("toolCalls").and_then(|x| x.as_array()) {
        for call in calls {
            let cid = call.get("id").and_then(|x| x.as_str()).unwrap_or("call");
            let name = call
                .get("name")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            emissions.push(emit_tool(
                "",
                &tool_id(sid, cid),
                sid,
                Some(eid.to_string()),
                None,
                name,
                "called",
                call.clone(),
            ));
        }
    }
    if v.get("role").and_then(|x| x.as_str()) == Some("toolResult") {
        if let Some(cid) = v.get("toolCallId").and_then(|x| x.as_str()) {
            emissions.push(emit_tool(
                "",
                &tool_id(sid, cid),
                sid,
                None,
                Some(eid.to_string()),
                None,
                "result",
                json!({"toolCallId": cid}),
            ));
        }
    }
}
