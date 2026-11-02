//! Grok CLI JSONL sessions (`~/.grok/sessions`).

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

pub struct GrokAdapter;

/// Text of a user message: a `user_message` event, or a chat-history line
/// whose role is `user`.
fn grok_user_text(v: &Value) -> Option<&str> {
    let ty = v.get("type").and_then(|t| t.as_str());
    if ty == Some("user_message") {
        return v
            .get("text")
            .or_else(|| v.get("content"))
            .and_then(message_leading_text);
    }
    if !matches!(ty, None | Some("user" | "message"))
        || v.get("role").and_then(|r| r.as_str()) != Some("user")
    {
        return None;
    }
    message_leading_text(v.get("content")?)
}

/// Resolve native session id for a Grok JSONL line.
/// Live events often put the id under `params.sessionId` / `params._meta.sessionId`
/// rather than top-level `session_id`. Falling back to `"default"` would collapse
/// every session on an installation into one cumulative usage row.
fn grok_native_session_id(v: &serde_json::Value, ctx: &AdapterContext) -> String {
    for path in [
        "/session_id",
        "/sessionId",
        "/params/sessionId",
        "/params/session_id",
        "/params/_meta/sessionId",
        "/params/_meta/session_id",
    ] {
        if let Some(s) = v.pointer(path).and_then(|x| x.as_str()) {
            if !s.is_empty() && s != "default" {
                return s.to_string();
            }
        }
    }
    // Path layout: .../sessions/<cwd-enc>/<session-uuid>/events.jsonl
    if let Some(name) = ctx
        .read_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        // UUID-like or non-empty session folder names
        if name.len() >= 8 && !name.ends_with(".jsonl") {
            return name.to_string();
        }
    }
    // Last resort: source-scoped identity (never a global "default", never bare filename).
    format!("src:{}", ctx.source.id)
}

impl Adapter for GrokAdapter {
    fn name(&self) -> &str {
        "grok"
    }
    fn parser_version(&self) -> &str {
        "0.2.1"
    }
    fn capabilities(&self) -> CapabilityManifest {
        // No subagent parent is recorded. Tool rows pair on call_id or tool_call_id.
        CapabilityManifest::new(
            "grok",
            self.parser_version(),
            vec!["jsonl_file".into()],
            false,
            false,
            true,
            16 * 1024 * 1024,
            vec!["grok-events-v1".into(), "grok-chat-history-v1".into()],
        )
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let name = ctx
            .read_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if name.contains("chat_history") {
            Ok("grok-chat-history-v1".into())
        } else {
            Ok("grok-events-v1".into())
        }
    }
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        let fp = self.schema_fingerprint(ctx)?;
        let parser = self.parser_version();
        jsonl_base(
            ctx,
            line,
            "grok",
            &fp,
            parser,
            grok_user_text,
            |v, hash, provider| {
                let ty = v
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                // Never collapse all files onto a synthetic "default" session.
                // Prefer explicit ids, then session dir name under ~/.grok/sessions/.
                let sess = grok_native_session_id(v, ctx);
                let sid = session_id(&ctx.installation_id, provider, &sess);
                let mut emissions = vec![emit_session(
                    "",
                    provider,
                    &sid,
                    Some(sess.clone()),
                    None,
                    json!({"source":"grok","schema": fp}),
                )];
                // chat_history lines use role/content without type sometimes
                let ty = if ty == "unknown" {
                    if v.get("role").is_some() {
                        "chat_message".into()
                    } else {
                        ty
                    }
                } else {
                    ty
                };
                let eid = event_id(&sid, &[&ty, hash]);
                let occurred = v
                    .get("ts")
                    .or_else(|| v.get("timestamp"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let event_type = match ty.as_str() {
                    "user_message" | "assistant_message" | "chat_message" | "system" | "user"
                    | "assistant" => "message",
                    "tool_call" | "tool_started" => "tool_call",
                    "tool_result" | "tool_completed" => "tool_result",
                    "turn_started" | "turn_completed" => "turn",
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
                    None,
                ));
                // Pair on `call_id` or `tool_call_id`. Chat history also uses `tool_calls[]`.
                if matches!(ty.as_str(), "tool_call" | "tool_started") {
                    if let Some(cid) = grok_call_id(v) {
                        let name = v
                            .get("name")
                            .or_else(|| v.get("tool_name"))
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string());
                        emissions.push(emit_tool(
                            "",
                            &tool_id(&sid, &cid),
                            &sid,
                            Some(eid.clone()),
                            None,
                            name,
                            "called",
                            v.clone(),
                        ));
                    }
                }
                if matches!(ty.as_str(), "tool_result" | "tool_completed") {
                    if let Some(cid) = grok_call_id(v) {
                        emissions.push(emit_tool(
                            "",
                            &tool_id(&sid, &cid),
                            &sid,
                            None,
                            Some(eid.clone()),
                            None,
                            "result",
                            v.clone(),
                        ));
                    }
                }
                if let Some(calls) = v
                    .get("tool_calls")
                    .or_else(|| v.pointer("/assistant/tool_calls"))
                    .and_then(|x| x.as_array())
                {
                    for call in calls {
                        let Some(cid) = call.get("id").and_then(|x| x.as_str()) else {
                            continue;
                        };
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
                if let Some(cid) = v
                    .pointer("/tool_result/tool_call_id")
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
                        v.clone(),
                    ));
                }
                (ty, ParseState::Complete, None, Some(sess), emissions)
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

fn grok_call_id(v: &serde_json::Value) -> Option<String> {
    v.get("call_id")
        .or_else(|| v.get("tool_call_id"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}
