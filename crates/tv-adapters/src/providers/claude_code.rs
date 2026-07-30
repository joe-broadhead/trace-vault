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

pub struct ClaudeCodeAdapter;

impl Adapter for ClaudeCodeAdapter {
    fn name(&self) -> &str {
        "claude-code"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "claude-code".into(),
            provider: "claude-code".into(),
            parser_version: self.parser_version().into(),
            source_kinds: vec!["jsonl_file".into()],
            supports_branches: true,
            supports_subagents: true,
            supports_tool_pairing: true,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["claude-code-jsonl-v1".into()],
        }
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("claude-code-jsonl-v1".into())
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
            "claude-code",
            "claude-code-jsonl-v1",
            parser,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let uuid = v
                    .get("uuid")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let sess = v
                    .get("sessionId")
                    .and_then(|x| x.as_str())
                    .unwrap_or("default");
                let sid = session_id(&ctx.installation_id, provider, sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess.into()),
                    None,
                    json!({
                        "isSidechain": v.get("isSidechain"),
                        "source": "claude-code"
                    }),
                )];
                let parent = v
                    .get("parentUuid")
                    .and_then(|x| x.as_str())
                    .map(|p| event_id(&sid, &["uuid", p]));
                let eid = event_id(&sid, &["uuid", uuid.as_deref().unwrap_or(hash)]);
                let occurred = v
                    .get("timestamp")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let event_type = match ty.as_str() {
                    "user" | "assistant" => "message",
                    other => other,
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
                        hex: hash.into(),
                    },
                    v.clone(),
                    parent,
                ));
                // tool_use / tool_result in content blocks
                if let Some(content) = v
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_array())
                {
                    for block in content {
                        let bty = block.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        if bty == "tool_use" {
                            let cid = block.get("id").and_then(|x| x.as_str()).unwrap_or("t");
                            let name = block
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
                                block.clone(),
                            ));
                        } else if bty == "tool_result" {
                            let cid = block
                                .get("tool_use_id")
                                .and_then(|x| x.as_str())
                                .unwrap_or("t");
                            emissions.push(emit_tool(
                                "",
                                &tool_id(&sid, cid),
                                &sid,
                                None,
                                Some(eid.clone()),
                                None,
                                "result",
                                block.clone(),
                            ));
                        }
                    }
                }
                let state = if matches!(
                    ty.as_str(),
                    "user"
                        | "assistant"
                        | "mode"
                        | "queue-operation"
                        | "file-history-snapshot"
                        | "permission-mode"
                        | "ai-title"
                        | "last-prompt"
                ) {
                    ParseState::Complete
                } else {
                    ParseState::Unknown
                };
                (ty, state, None, uuid, emissions)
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
