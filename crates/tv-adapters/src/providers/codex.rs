//! Codex rollout JSONL files (`~/.codex/sessions`).

use crate::capability::CapabilityManifest;
use crate::providers::common::{
    emit_event, emit_session, emit_tool, event_id, file_session_key, jsonl_base,
    message_leading_text, recall_file_session, remember_file_session, session_id, tool_id_by_call,
};
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::{ParseState, RawRecordEnvelope};
use tv_domain::source::SourceCursor;

pub struct CodexAdapter;

/// Prefixes of the user-role messages Codex injects before the prompt:
/// repository instructions and environment context.
const CODEX_INJECTED: &[&str] = &[
    "<user_instructions>",
    "<environment_context>",
    "<INSTRUCTIONS>",
    "# AGENTS.md instructions",
];

/// Text of a prompt the user gave: a `user` message item or a `user_message`
/// event. Injected instructions and context are not the user's prompt.
fn codex_user_text(v: &Value) -> Option<&str> {
    let payload = v.get("payload")?;
    let outer = v.get("type").and_then(|t| t.as_str())?;
    let inner = payload.get("type").and_then(|t| t.as_str())?;
    let text = match (outer, inner) {
        ("response_item", "message") => {
            if payload.get("role").and_then(|r| r.as_str()) != Some("user") {
                return None;
            }
            message_leading_text(payload.get("content")?)?
        }
        ("event_msg", "user_message") => payload.get("message").and_then(|m| m.as_str())?,
        _ => return None,
    };
    let start = text.trim_start();
    if CODEX_INJECTED
        .iter()
        .any(|prefix| start.starts_with(prefix))
    {
        return None;
    }
    Some(text)
}

/// Resolve native session for a Codex rollout line.
/// Uses the session established by the file's `session_meta` line for the
/// lines after it. Never treat ordinary event/message `payload.id` as a
/// session id: that would split one rollout into a session per message.
fn codex_native_session(
    v: &serde_json::Value,
    payload: &serde_json::Value,
    outer: &str,
    ctx: &AdapterContext,
) -> String {
    let sk = file_session_key(ctx);
    // session_meta carries the session id — establish context for later lines.
    if outer == "session_meta" {
        if let Some(s) = payload.get("id").and_then(|x| x.as_str()) {
            if !s.is_empty() {
                remember_file_session(&sk, s);
                return s.to_string();
            }
        }
        if let Some(s) = payload.get("session_id").and_then(|x| x.as_str()) {
            if !s.is_empty() {
                remember_file_session(&sk, s);
                return s.to_string();
            }
        }
    }
    // Explicit session fields only — not /payload/id (message/tool ids).
    for path in [
        "/session_id",
        "/sessionId",
        "/payload/session_id",
        "/payload/sessionId",
    ] {
        if let Some(s) = v.pointer(path).and_then(|x| x.as_str()) {
            if !s.is_empty() && s != "default" {
                remember_file_session(&sk, s);
                return s.to_string();
            }
        }
    }
    // Inherit last session established in this file (stateful reconstruction).
    if let Some(s) = recall_file_session(&sk) {
        return s;
    }
    // Path: .../sessions/<session-id>/... or rollout file stem
    if let Some(name) = ctx
        .read_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        if name.len() >= 8 && !name.ends_with(".jsonl") {
            return name.to_string();
        }
    }
    if let Some(stem) = ctx.read_path.file_stem().and_then(|s| s.to_str()) {
        if stem.starts_with("rollout-") || stem.len() >= 8 {
            return format!("file:{stem}");
        }
    }
    format!("src:{}", ctx.source.id)
}

impl Adapter for CodexAdapter {
    fn name(&self) -> &str {
        "codex"
    }
    fn parser_version(&self) -> &str {
        "0.2.2"
    }
    fn capabilities(&self) -> CapabilityManifest {
        // Session parent is always empty. The rollout model stays shallow.
        CapabilityManifest::new(
            "codex",
            self.parser_version(),
            vec!["jsonl_file".into()],
            false,
            false,
            true,
            32 * 1024 * 1024,
            vec!["codex-rollout-v1".into()],
        )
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
            codex_user_text,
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
                // Never collapse all rollout rows onto an installation-wide
                // "default" session, which would merge unrelated rollouts.
                // Prefer native session ids, then parent dir, then source.
                let sess = codex_native_session(v, &payload, outer.as_str(), ctx);
                let sid = session_id(&ctx.installation_id, provider, &sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess.clone()),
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
                    (
                        "response_item",
                        "function_call" | "custom_tool_call" | "tool_search_call",
                    ) => "tool_call",
                    (
                        "response_item",
                        "function_call_output" | "custom_tool_call_output" | "tool_search_output",
                    ) => "tool_result",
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
                // Tool identity must be stable across call/result even when native
                // session resolution drifts between lines (history.jsonl / multi-session
                // rollouts). Pair on installation+provider+call_id, not session_id.
                if matches!(
                    inner.as_str(),
                    "function_call" | "custom_tool_call" | "tool_search_call"
                ) {
                    if let Some(cid) = &call_id {
                        let name = payload
                            .get("name")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string());
                        emissions.push(emit_tool(
                            "",
                            &tool_id_by_call(&ctx.installation_id, provider, cid),
                            &sid,
                            Some(eid.clone()),
                            None,
                            name,
                            "called",
                            payload.clone(),
                        ));
                    }
                }
                if matches!(
                    inner.as_str(),
                    "function_call_output" | "custom_tool_call_output" | "tool_search_output"
                ) {
                    if let Some(cid) = &call_id {
                        emissions.push(emit_tool(
                            "",
                            &tool_id_by_call(&ctx.installation_id, provider, cid),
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
                            Some(sess)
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
