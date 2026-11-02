use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, jsonl_base, message_leading_text, session_id,
    tool_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct ClaudeCodeAdapter;

/// Text of a message the user typed. Tool results (`toolUseResult` or a
/// `tool_result` block), harness-injected meta lines, compaction summaries
/// and subagent (sidechain) prompts are `user` lines the user did not write.
fn claude_user_text(v: &Value) -> Option<&str> {
    if v.get("type").and_then(|t| t.as_str()) != Some("user") || v.get("toolUseResult").is_some() {
        return None;
    }
    let flagged = |key: &str| v.get(key).and_then(|x| x.as_bool()) == Some(true);
    if flagged("isMeta") || flagged("isSidechain") || flagged("isCompactSummary") {
        return None;
    }
    let message = v.get("message")?;
    if message.get("role").and_then(|r| r.as_str()) != Some("user") {
        return None;
    }
    message_leading_text(message.get("content")?)
}

impl Adapter for ClaudeCodeAdapter {
    fn name(&self) -> &str {
        "claude-code"
    }
    fn parser_version(&self) -> &str {
        "0.2.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "claude-code",
            self.parser_version(),
            vec!["jsonl_file".into()],
            true,
            false,
            true,
            16 * 1024 * 1024,
            vec!["claude-code-jsonl-v1".into()],
        )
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
            claude_user_text,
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
