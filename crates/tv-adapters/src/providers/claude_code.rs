//! Claude Code JSONL sessions (`~/.claude/projects`), including subagent
//! (sidechain) sessions.

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, jsonl_base, message_leading_text, session_id,
    time_ordered_sequence, tool_id,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct ClaudeCodeAdapter;

/// Native id of the subagent (sidechain) session a line belongs to, under the
/// parent `session`: its `agentId`, else an `agent-<id>.jsonl` file name, else
/// one sidechain per parent for older inline logs that carry neither.
fn sidechain_native_id(v: &Value, ctx: &AdapterContext, session: &str) -> String {
    let agent = v
        .get("agentId")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            ctx.source
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|stem| stem.strip_prefix("agent-"))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });
    match agent {
        Some(agent) => format!("{session}/agent/{agent}"),
        None => format!("{session}/sidechain"),
    }
}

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
        "0.3.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::new(
            "claude-code",
            self.parser_version(),
            vec!["jsonl_file".into()],
            true,
            true,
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
                let parent_sid = session_id(&ctx.installation_id, provider, sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &parent_sid,
                    Some(sess.into()),
                    None,
                    json!({"source": "claude-code"}),
                )];
                // A subagent's turns are its own session, linked to the parent.
                // The parent is emitted too, so the link resolves even when the
                // subagent file is read first or alone.
                let sid = if v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) {
                    let child = sidechain_native_id(v, ctx, sess);
                    let child_sid = session_id(&ctx.installation_id, provider, &child);
                    emissions.push(emit_session(
                        "",
                        provider,
                        &child_sid,
                        Some(child),
                        Some(parent_sid),
                        json!({
                            "isSidechain": true,
                            "agentId": v.get("agentId"),
                            "source": "claude-code"
                        }),
                    ));
                    child_sid
                } else {
                    parent_sid
                };
                let parent = v
                    .get("parentUuid")
                    .and_then(|x| x.as_str())
                    .map(|p| event_id(&sid, &["uuid", p]));
                let eid = event_id(&sid, &["uuid", uuid.as_deref().unwrap_or(hash)]);
                let occurred = v
                    .get("timestamp")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                // A session's lines can come from several files (a resumed
                // session, subagent logs), so time orders before byte offset.
                let sequence = time_ordered_sequence(occurred.as_deref(), line.byte_start);
                let event_type = match ty.as_str() {
                    "user" | "assistant" => "message",
                    other => other,
                };
                emissions.push(emit_event(
                    "",
                    &eid,
                    &sid,
                    sequence,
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
