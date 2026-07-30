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

pub struct CodexAdapter;

impl Adapter for CodexAdapter {
    fn name(&self) -> &str {
        "codex"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "codex".into(),
            provider: "codex".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["jsonl_file".into()],
            supports_branches: true,
            supports_subagents: false,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 32 * 1024 * 1024,
            schema_fingerprints: vec!["codex-rollout-v1".into()],
        }
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("codex-rollout-v1".into())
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
            "codex",
            "codex-rollout-v1",
            parser,
            |v, hash, provider| {
                let outer = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let payload = v.get("payload").cloned().unwrap_or(json!({}));
                let inner = payload
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let sess = if outer == "session_meta" {
                    payload
                        .get("id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("default")
                } else {
                    "default"
                };
                // Prefer session from path-scoped default; for fixtures use payload id when present
                let sess = if outer == "session_meta" {
                    sess
                } else {
                    // Keep per-file session via content hash seed when unknown
                    "default"
                };
                let sid = session_id(&ctx.installation_id, provider, sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess.into()),
                    None,
                    json!({"source":"codex","outer_type": outer}),
                )];
                let call_id = payload
                    .get("call_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let native_type = if inner.is_empty() {
                    outer.clone()
                } else {
                    format!("{outer}/{inner}")
                };
                let eid = event_id(&sid, &[&native_type, hash]);
                let occurred = v
                    .get("timestamp")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let event_type = match (outer.as_str(), inner.as_str()) {
                    ("session_meta", _) => "session_start",
                    ("turn_context", _) => "turn_context",
                    ("response_item", "message") => "message",
                    ("response_item", "function_call") => "tool_call",
                    ("response_item", "function_call_output") => "tool_result",
                    ("event_msg", _) => "event_msg",
                    _ => "codex_event",
                };
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    None,
                    event_type,
                    &native_type,
                    occurred,
                    ContentHash {
                        algo: HashAlgo::Sha256,
                        hex: hash.into(),
                    },
                    v.clone(),
                    None,
                ));
                if inner == "function_call" {
                    if let Some(cid) = &call_id {
                        let name = payload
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
                            payload.clone(),
                        ));
                    }
                }
                if inner == "function_call_output" {
                    if let Some(cid) = &call_id {
                        emissions.push(emit_tool(
                            "",
                            &tool_id(&sid, cid),
                            &sid,
                            None,
                            Some(eid.clone()),
                            None,
                            "result",
                            payload.clone(),
                        ));
                    }
                }
                (
                    native_type,
                    ParseState::Complete,
                    None,
                    call_id.or_else(|| {
                        if outer == "session_meta" {
                            Some(sess.into())
                        } else {
                            None
                        }
                    }),
                    emissions,
                )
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
