use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, file_session_key, jsonl_base,
    recall_file_session, remember_file_session, session_id, tool_id,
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
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "pi".into(),
            provider: "pi".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["jsonl_file".into()],
            supports_branches: true,
            supports_subagents: false,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["pi-jsonl-v3".into()],
        }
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
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let native_id = v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string());
                // Stateful file session context (audit re-P1): prefer explicit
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
                let event_type = match ty.as_str() {
                    "session" => "session_start",
                    "message" => "message",
                    "model_change" => "model_change",
                    other => other,
                };
                let state = if ty == "unknown" || ty.starts_with("unknown") {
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
                    line_hash(hash),
                    v.clone(),
                    parent,
                ));
                if let Some(calls) = v.get("toolCalls").and_then(|x| x.as_array()) {
                    for call in calls {
                        let cid = call.get("id").and_then(|x| x.as_str()).unwrap_or("call");
                        let name = call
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
                            call.clone(),
                        ));
                    }
                }
                if ty == "message" && v.get("role").and_then(|x| x.as_str()) == Some("toolResult") {
                    if let Some(cid) = v.get("toolCallId").and_then(|x| x.as_str()) {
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

fn line_hash(hex: &str) -> tv_domain::hash::ContentHash {
    tv_domain::hash::ContentHash {
        algo: tv_domain::hash::HashAlgo::Sha256,
        hex: hex.to_string(),
    }
}
