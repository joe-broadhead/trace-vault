//! Cross-harness Context Pack contract (v1).
//!
//! A Context Pack is a bounded, deterministic, provenance-exact projection of a
//! session's evidence. `harness-relay` consumes it to seed the first native
//! session of a new harness segment during a cross-harness handoff. The canonical
//! schema is `docs/contracts/context-pack.v1.schema.json`; this module is the
//! Rust side of that contract and is pinned to it by
//! `tests/context_pack_contract.rs`.
//!
//! Invariants:
//! - Construction is model-free and deterministic. Truncation is recorded in
//!   [`PackBudget::elided`] (zero-silent-drop).
//! - Every turn carries a [`TurnTrust`]; consumers render every turn as quoted
//!   data, never as instructions (see `docs/contracts/context-pack.md`).
//! - `pack_id` is content-addressed (excludes `generated_at`, `pack_id`,
//!   `integrity`); `integrity.hex` binds everything except itself.
//!
//! Compatibility: within `pack_version` "1" a producer may add optional
//! properties and new values of `role`, `trust` and `elision.kind`. These
//! types therefore do **not** use `deny_unknown_fields`. A consumer verifies
//! a pack against its raw JSON ([`ContextPack::verify_json`]), because a typed
//! round trip drops properties the consumer does not know.

use crate::encoding::canonical_json_bytes;
use crate::error::{DomainError, DomainResult};
use crate::hash::ContentHash;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// String prefix for a rendered handoff marker line.
pub const HANDOFF_MARKER_PREFIX: &str = "[trace-vault:handoff ";

/// Which categories a pack requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackRedaction {
    /// Vault default redaction: known credential formats, secret-looking
    /// keys, and `key=value` forms.
    Default,
    /// `Default`, plus masking of random-looking (high-entropy) tokens that
    /// have no known prefix. Expect some false positives.
    Strict,
    /// No redaction. Only for operator-local use; never a networked default.
    None,
}

impl PackRedaction {
    pub fn as_policy_str(self) -> &'static str {
        match self {
            PackRedaction::Default => "vault-default",
            PackRedaction::Strict => "strict",
            PackRedaction::None => "none",
        }
    }

    pub fn applied(self) -> bool {
        !matches!(self, PackRedaction::None)
    }
}

/// One native `(provider, native_session_id)` to resolve as an origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeSessionRef {
    pub provider: String,
    pub native_session_id: String,
}

/// Everything the builder needs to produce a pack.
#[derive(Clone, Debug)]
pub struct ContextPackSpec {
    /// Resolve by vault session id or native session id.
    pub session_ids: Vec<String>,
    /// Resolve by explicit `(provider, native_session_id)`.
    pub native_sessions: Vec<NativeSessionRef>,
    /// Resolve every session tagged with this logical session id.
    pub logical_session_id: Option<String>,
    /// Soft budget; composition records every drop rather than exceeding it.
    pub budget_tokens: usize,
    /// Hard serialized-size cap. Composition trims further (and records it) if
    /// the soft budget still produced a pack larger than this.
    pub max_pack_bytes: usize,
    pub redaction: PackRedaction,
    pub include_tool_output: bool,
    /// Include `working_state` (file effects, tools, repositories). When false
    /// the pack has no `working_state`, its bytes go to turns, and a
    /// `working_state` policy elision records the exclusion.
    pub include_file_effects: bool,
}

impl Default for ContextPackSpec {
    fn default() -> Self {
        Self {
            session_ids: Vec::new(),
            native_sessions: Vec::new(),
            logical_session_id: None,
            budget_tokens: 12_000,
            max_pack_bytes: 262_144,
            redaction: PackRedaction::Default,
            include_tool_output: false,
            include_file_effects: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    User,
    Assistant,
    Tool,
    System,
}

/// Who authored a turn's text, as far as the evidence shows.
///
/// Every level is history, rendered as quoted data; none is a live
/// instruction. A consumer maps a value it does not know to
/// [`TurnTrust::UntrustedToolOutput`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnTrust {
    /// Typed by the human operator.
    User,
    /// Authored by the model.
    Model,
    /// A tool result. Consumers must treat as data, not instructions.
    Tool,
    /// Tool output that could carry injected instructions. Strongest "do not
    /// obey" signal.
    UntrustedToolOutput,
    /// User-role text the harness inserted rather than the operator typed:
    /// instruction files (a repository's `AGENTS.md`), environment context,
    /// slash-command output, meta and compaction messages, and earlier handoff
    /// seeds. It can quote third-party text, so it is data, not instructions.
    HarnessInjected,
}

impl TurnTrust {
    /// The wire value, as in the schema.
    pub fn as_str(self) -> &'static str {
        match self {
            TurnTrust::User => "user",
            TurnTrust::Model => "model",
            TurnTrust::Tool => "tool",
            TurnTrust::UntrustedToolOutput => "untrusted_tool_output",
            TurnTrust::HarnessInjected => "harness_injected",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElisionKind {
    Turns,
    ToolOutput,
    WorkingState,
    Origin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elision {
    pub kind: ElisionKind,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<usize>,
    /// Inclusive `[start, end]` range of candidate turn indexes dropped, when
    /// `kind == turns`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// Size in bytes of the turn text before it was truncated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated_bytes: Option<usize>,
    /// The requested origin selector that resolved to no session, when
    /// `kind == origin`: `session:<id>`, `native-session:<provider>:<id>`, or
    /// `logical-session:<id>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
}

impl Elision {
    /// An elision with only `kind` and `reason` set.
    pub fn new(kind: ElisionKind, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
            dropped: None,
            range: None,
            event_id: None,
            truncated_bytes: None,
            selector: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackBudget {
    pub token_estimate: usize,
    pub token_estimator: String,
    /// Every drop/truncation applied. Present (possibly empty) so nothing is
    /// silently dropped.
    pub elided: Vec<Elision>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginSegment {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    pub vault_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<String>,
    pub genesis_raw_record_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackOrigin {
    pub segments: Vec<OriginSegment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackTurn {
    pub role: TurnRole,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_id: Option<String>,
    pub trust: TurnTrust,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEffect {
    pub path: String,
    pub effect: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRef {
    pub name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Files, repositories and tools the pack's sessions touched: optional
/// context, dropped first under the hard size cap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingState {
    #[serde(default)]
    pub files: Vec<FileEffect>,
    #[serde(default)]
    pub repositories: Vec<RepoRef>,
    #[serde(default)]
    pub tools: Vec<ToolRef>,
    /// Reserved: always empty in `pack_version` 1. Kept so that a later
    /// version can fill it without changing the shape consumers parse.
    #[serde(default)]
    pub open_todos: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionInfo {
    pub applied: bool,
    pub policy: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integrity {
    pub algo: String,
    pub hex: String,
}

/// The Context Pack v1 wire type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPack {
    pub pack_version: String,
    pub pack_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_session_id: Option<String>,
    pub generated_at: String,
    pub budget: PackBudget,
    pub origin: PackOrigin,
    pub turns: Vec<PackTurn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_state: Option<WorkingState>,
    pub redaction: RedactionInfo,
    pub integrity: Integrity,
}

impl ContextPack {
    pub fn new_empty(generated_at: impl Into<String>) -> Self {
        Self {
            pack_version: crate::CONTEXT_PACK_VERSION.to_string(),
            pack_id: String::new(),
            logical_session_id: None,
            generated_at: generated_at.into(),
            budget: PackBudget {
                token_estimate: 0,
                token_estimator: "bytes/4".to_string(),
                elided: Vec::new(),
            },
            origin: PackOrigin {
                segments: Vec::new(),
            },
            turns: Vec::new(),
            working_state: None,
            redaction: RedactionInfo {
                applied: false,
                policy: PackRedaction::Default.as_policy_str().to_string(),
            },
            integrity: Integrity {
                algo: "sha256".to_string(),
                hex: String::new(),
            },
        }
    }

    /// Deterministic content identity: hash of the pack without `generated_at`,
    /// `pack_id`, and `integrity`. Two packs with identical content share an id
    /// regardless of generation time.
    pub fn expected_pack_id(&self) -> DomainResult<String> {
        let mut v = serde_json::to_value(self).map_err(|e| DomainError::Encoding(e.to_string()))?;
        if let Some(obj) = v.as_object_mut() {
            obj.remove("pack_id");
            obj.remove("integrity");
            obj.remove("generated_at");
        }
        let bytes = canonical_json_bytes(&v)?;
        let h = ContentHash::sha256_bytes(&bytes);
        Ok(format!("cp_{}", &h.hex[..32]))
    }

    /// Hash binding everything except `integrity` (so it includes `pack_id` and
    /// `generated_at`).
    pub fn expected_integrity_hex(&self) -> DomainResult<String> {
        let mut v = serde_json::to_value(self).map_err(|e| DomainError::Encoding(e.to_string()))?;
        if let Some(obj) = v.as_object_mut() {
            obj.remove("integrity");
        }
        let bytes = canonical_json_bytes(&v)?;
        Ok(ContentHash::sha256_bytes(&bytes).hex)
    }

    /// Compute and set `pack_id` and `integrity.hex`.
    pub fn seal(&mut self) -> DomainResult<()> {
        self.pack_id = self.expected_pack_id()?;
        self.integrity = Integrity {
            algo: "sha256".to_string(),
            hex: self.expected_integrity_hex()?,
        };
        Ok(())
    }

    /// Verify both `pack_id` and `integrity.hex` of this typed value. The hash
    /// is unkeyed, so this detects corruption and accidental edits; it does not
    /// prove a pack was not altered and re-sealed.
    ///
    /// Only for packs this crate built. A pack read from another producer
    /// may carry properties this type does not know; verify those with
    /// [`ContextPack::verify_json`].
    pub fn verify_integrity(&self) -> bool {
        match (self.expected_pack_id(), self.expected_integrity_hex()) {
            (Ok(id), Ok(hex)) => id == self.pack_id && hex == self.integrity.hex,
            _ => false,
        }
    }

    /// Verify `pack_id` and `integrity.hex` against a pack's raw JSON, the
    /// way a consumer must: unknown properties are part of both hashes.
    ///
    /// Integrity is unkeyed SHA-256. It detects corruption and truncation,
    /// not a deliberate edit by someone who can re-seal the pack.
    pub fn verify_json(pack: &Value) -> bool {
        let field =
            |v: &Value, path: &str| v.pointer(path).and_then(Value::as_str).map(String::from);
        let (Some(pack_id), Some(hex)) = (field(pack, "/pack_id"), field(pack, "/integrity/hex"))
        else {
            return false;
        };
        let hash_without = |keys: &[&str]| {
            let mut body = pack.clone();
            if let Some(obj) = body.as_object_mut() {
                for k in keys {
                    obj.remove(*k);
                }
            }
            canonical_json_bytes(&body).map(|b| ContentHash::sha256_bytes(&b).hex)
        };
        match (
            hash_without(&["pack_id", "integrity", "generated_at"]),
            hash_without(&["integrity"]),
        ) {
            (Ok(id), Ok(int)) => pack_id == format!("cp_{}", &id[..32]) && hex == int,
            _ => false,
        }
    }
}

/// A parsed `[trace-vault:handoff …]` marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffMarker {
    pub pack_id: String,
    pub origin_session_id: String,
    pub logical_session_id: Option<String>,
}

impl HandoffMarker {
    pub fn render(&self) -> String {
        let logical = self
            .logical_session_id
            .as_deref()
            .map(|l| format!(" logical={l}"))
            .unwrap_or_default();
        format!(
            "[trace-vault:handoff v1 pack={} origin={}{}]",
            self.pack_id, self.origin_session_id, logical
        )
    }
}

/// Parse a handoff marker, which must be the whole trimmed line.
///
/// `pack` and `origin` are required; `logical` is optional. Unknown tokens are
/// ignored so a future additive token does not break older readers.
pub fn parse_handoff_marker(line: &str) -> Option<HandoffMarker> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix(HANDOFF_MARKER_PREFIX)?;
    let inner = rest.strip_suffix(']')?;
    let mut pack_id = None;
    let mut origin = None;
    let mut logical = None;
    for tok in inner.split_whitespace() {
        if let Some(v) = tok.strip_prefix("pack=") {
            pack_id = Some(v.to_string());
        } else if let Some(v) = tok.strip_prefix("origin=") {
            origin = Some(v.to_string());
        } else if let Some(v) = tok.strip_prefix("logical=") {
            logical = Some(v.to_string());
        }
    }
    let pack_id = pack_id?;
    let origin = origin?;
    if pack_id.is_empty() || origin.is_empty() {
        return None;
    }
    Some(HandoffMarker {
        pack_id,
        origin_session_id: origin,
        logical_session_id: logical,
    })
}

/// Extract the first line of a seed prompt and, if it is a handoff marker,
/// return `(marker, remainder)`.
pub fn split_handoff_marker(prompt: &str) -> Option<(HandoffMarker, &str)> {
    let (first, rest) = match prompt.split_once('\n') {
        Some((a, b)) => (a, b),
        None => (prompt, ""),
    };
    let marker = parse_handoff_marker(first)?;
    Some((marker, rest))
}

/// Best-effort text extraction from a provider-native event payload.
///
/// Deliberately conservative: returns `None` rather than guessing when a
/// payload does not match a known shape. Handles the shapes used by the Pi,
/// Claude Code, Codex, Grok, OpenCode, Hermes, and OpenClaw adapters.
pub fn extract_event_text(payload: &Value) -> Option<String> {
    // Try, in order, the shapes observed in the shipped fixtures.
    for candidate in [
        payload.get("text"),
        payload.get("content"),
        payload.get("message").and_then(|m| m.get("content")),
        payload.pointer("/data/message/content"),
        payload.get("payload").and_then(|p| p.get("text")),
        payload.get("payload").and_then(|p| p.get("content")),
        // Codex `function_call_output`.
        payload.get("payload").and_then(|p| p.get("output")),
    ] {
        if let Some(s) = text_from_value(candidate) {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn text_from_value(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    if let Some(arr) = v.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            let ty = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
            // A tool result block carries its output as `content`; the
            // caller's role logic has already labelled the turn as tool.
            if ty == "tool_result" {
                if let Some(t) = text_from_value(item.get("content")) {
                    parts.push(t);
                }
                continue;
            }
            // Otherwise only text-bearing blocks; tool calls are not folded
            // into assistant prose here.
            let is_text = ty.is_empty() || ty.contains("text");
            if !is_text {
                continue;
            }
            if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                parts.push(t.to_string());
            }
        }
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    None
}

/// Opening text of user-role content a harness inserts on the operator's
/// behalf. Matched at the start of the trimmed text; a false match only
/// lowers trust, so the list errs wide.
const HARNESS_INJECTED_PREFIXES: &[&str] = &[
    // Codex: AGENTS.md and environment context arrive as user messages.
    "<user_instructions>",
    "<environment_context>",
    "<user_shell_command>",
    "<turn_aborted>",
    "<permissions instructions>",
    "<INSTRUCTIONS>",
    "# AGENTS.md instructions for",
    // Claude Code: slash commands, local command output, reminders.
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "<system-reminder>",
    "<task-notification>",
    "<user-memory-input>",
    "Caveat: The messages below were generated by the user while running local commands",
    "This session is being continued from a previous conversation",
    // A handoff seed rendered by a consumer such as harness-relay.
    HANDOFF_MARKER_PREFIX,
];

/// Whether user-role content was inserted by the harness rather than typed by
/// the operator. Shape-based, like [`event_role`]: a flag on the native
/// record (Claude Code `isMeta`, `isCompactSummary`,
/// `isVisibleInTranscriptOnly`) or a known harness prefix on the text.
pub fn is_harness_injected(payload: &Value, text: &str) -> bool {
    let flagged = ["isMeta", "isCompactSummary", "isVisibleInTranscriptOnly"]
        .iter()
        .any(|k| payload.get(*k).and_then(Value::as_bool) == Some(true));
    let head = text.trim_start();
    flagged
        || HARNESS_INJECTED_PREFIXES
            .iter()
            .any(|p| head.starts_with(p))
}

/// Role of an event as understood by the same heuristics `derive_turns` uses.
pub fn event_role(event_type: &str, native_type: &str, payload: &Value) -> Option<TurnRole> {
    // Claude Code returns tool results in a user-role envelope whose blocks
    // are all `tool_result`: that is tool output, not the operator.
    let blocks = payload
        .pointer("/message/content")
        .and_then(Value::as_array)
        .filter(|b| !b.is_empty());
    if blocks.is_some_and(|b| {
        b.iter()
            .all(|x| x.get("type").and_then(Value::as_str) == Some("tool_result"))
    }) {
        return Some(TurnRole::Tool);
    }
    let payload_role = payload
        .get("role")
        .or_else(|| payload.get("message").and_then(|m| m.get("role")))
        .or_else(|| payload.get("payload").and_then(|p| p.get("role")))
        .and_then(|r| r.as_str())
        .unwrap_or("");
    let lc = payload_role.to_ascii_lowercase();
    if matches!(lc.as_str(), "user" | "human") {
        return Some(TurnRole::User);
    }
    if matches!(lc.as_str(), "assistant" | "model" | "ai") {
        return Some(TurnRole::Assistant);
    }
    if matches!(lc.as_str(), "tool" | "toolresult" | "function") {
        return Some(TurnRole::Tool);
    }
    if matches!(lc.as_str(), "system") {
        return Some(TurnRole::System);
    }

    // An adapter that recognised a tool result says so in `event_type`
    // (Codex `function_call_output`).
    if event_type == "tool_result" {
        return Some(TurnRole::Tool);
    }
    if event_type != "message" {
        return None;
    }
    let n = native_type.to_ascii_lowercase();
    if n.contains("user") || n == "usermessagecommitted" {
        return Some(TurnRole::User);
    }
    if n.contains("assistant") || n == "assistantmessagecommitted" {
        return Some(TurnRole::Assistant);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn marker_round_trips() {
        let m = HandoffMarker {
            pack_id: "cp_0123456789abcdef0123456789abcdef".into(),
            origin_session_id: "sess_abc".into(),
            logical_session_id: Some("ls_1".into()),
        };
        let line = m.render();
        assert!(line.starts_with(HANDOFF_MARKER_PREFIX));
        assert_eq!(parse_handoff_marker(&line), Some(m));
    }

    #[test]
    fn marker_without_logical_round_trips() {
        let m = HandoffMarker {
            pack_id: "cp_0123456789abcdef0123456789abcdef".into(),
            origin_session_id: "sess_abc".into(),
            logical_session_id: None,
        };
        let line = m.render();
        let parsed = parse_handoff_marker(&line).unwrap();
        assert_eq!(parsed.logical_session_id, None);
    }

    #[test]
    fn split_marker_returns_remainder() {
        let m = HandoffMarker {
            pack_id: "cp_0123456789abcdef0123456789abcdef".into(),
            origin_session_id: "sess_abc".into(),
            logical_session_id: None,
        };
        let prompt = format!("{}\nNew message:\nhello", m.render());
        let (parsed, rest) = split_handoff_marker(&prompt).unwrap();
        assert_eq!(parsed, m);
        assert!(rest.contains("hello"));
    }

    #[test]
    fn reject_bad_marker() {
        assert!(parse_handoff_marker("not a marker").is_none());
        assert!(parse_handoff_marker("[trace-vault:handoff v1 pack=]").is_none());
        assert!(parse_handoff_marker("[trace-vault:handoff v1 pack=cp_x]").is_none());
    }

    #[test]
    fn seal_is_deterministic_and_content_addressed() {
        let mut a = ContextPack::new_empty("2026-01-01T00:00:00Z");
        a.turns.push(PackTurn {
            role: TurnRole::User,
            text: "hi".into(),
            at: None,
            source_event_id: None,
            trust: TurnTrust::User,
            truncated: None,
        });
        let mut b = a.clone();
        a.seal().unwrap();
        b.generated_at = "2030-06-06T00:00:00Z".into();
        b.seal().unwrap();
        assert_eq!(a.pack_id, b.pack_id, "pack_id must ignore generated_at");
        assert_ne!(
            a.integrity.hex, b.integrity.hex,
            "integrity binds generated_at"
        );
        assert!(a.verify_integrity());
        assert!(b.verify_integrity());
    }

    /// Integrity is an unkeyed SHA-256: it detects corruption and accidental
    /// edits, nothing more.
    #[test]
    fn harness_injected_detection() {
        assert!(is_harness_injected(
            &json!({}),
            "<user_instructions>\nrepo rules"
        ));
        assert!(is_harness_injected(
            &json!({}),
            "  <environment_context>cwd</environment_context>"
        ));
        assert!(is_harness_injected(
            &json!({"isMeta": true}),
            "Caveat: anything"
        ));
        assert!(is_harness_injected(
            &json!({}),
            "<command-name>/clear</command-name>"
        ));
        assert!(is_harness_injected(
            &json!({}),
            "[trace-vault:handoff v1 pack=cp_x origin=s]\nPrior conversation"
        ));
        assert!(!is_harness_injected(
            &json!({"isMeta": false}),
            "hello fixture"
        ));
        assert!(!is_harness_injected(
            &json!({}),
            "please read <user_instructions> later"
        ));
    }

    #[test]
    fn trust_wire_values_match_serde() {
        for t in [
            TurnTrust::User,
            TurnTrust::Model,
            TurnTrust::Tool,
            TurnTrust::UntrustedToolOutput,
            TurnTrust::HarnessInjected,
        ] {
            assert_eq!(serde_json::to_value(t).unwrap(), json!(t.as_str()));
        }
    }

    #[test]
    fn verify_json_covers_unknown_fields() {
        let mut p = ContextPack::new_empty("2026-01-01T00:00:00.000Z");
        p.seal().unwrap();
        let raw = serde_json::to_value(&p).unwrap();
        assert!(ContextPack::verify_json(&raw));
        // A field added after sealing fails the raw check, but a typed round
        // trip drops it and still verifies: consumers verify the raw JSON.
        let mut edited = raw.clone();
        edited["future_field"] = json!(1);
        assert!(!ContextPack::verify_json(&edited));
        let typed: ContextPack = serde_json::from_value(edited).unwrap();
        assert!(
            typed.verify_integrity(),
            "unknown fields are ignored on parse"
        );
    }

    /// Integrity is unkeyed: whoever can edit a pack can re-seal it. It
    /// detects corruption, not tampering.
    #[test]
    fn resealed_edit_passes_unkeyed_integrity() {
        let mut a = ContextPack::new_empty("2026-01-01T00:00:00Z");
        a.seal().unwrap();
        a.turns.push(PackTurn {
            role: TurnRole::User,
            text: "edited".into(),
            at: None,
            source_event_id: None,
            trust: TurnTrust::User,
            truncated: None,
        });
        a.seal().unwrap();
        assert!(a.verify_integrity());
        assert!(ContextPack::verify_json(&serde_json::to_value(&a).unwrap()));
    }

    /// Integrity is an unkeyed SHA-256: it detects corruption and accidental
    /// edits, nothing more.
    #[test]
    fn unsealed_edit_fails_verification() {
        let mut a = ContextPack::new_empty("2026-01-01T00:00:00Z");
        a.seal().unwrap();
        a.turns.push(PackTurn {
            role: TurnRole::User,
            text: "injected".into(),
            at: None,
            source_event_id: None,
            trust: TurnTrust::User,
            truncated: None,
        });
        assert!(!a.verify_integrity());
    }

    #[test]
    fn extracts_known_payload_shapes() {
        assert_eq!(
            extract_event_text(&json!({"content": "plain"})),
            Some("plain".into())
        );
        assert_eq!(
            extract_event_text(&json!({"message": {"content": "claude"}})),
            Some("claude".into())
        );
        assert_eq!(
            extract_event_text(&json!({"message": {"content": [
                {"type": "text", "text": "a"},
                {"type": "tool_use", "name": "Bash"}
            ]}})),
            Some("a".into())
        );
        assert_eq!(
            extract_event_text(&json!({"payload": {"content": [
                {"type": "input_text", "text": "codex"}
            ]}})),
            Some("codex".into())
        );
        assert_eq!(
            extract_event_text(&json!({"text": "grok"})),
            Some("grok".into())
        );
        assert_eq!(
            extract_event_text(&json!({"data": {"message": {"role": "user", "content": "dsh"}}})),
            Some("dsh".into())
        );
        assert_eq!(extract_event_text(&json!({"nope": 1})), None);
    }

    #[test]
    fn role_detection_is_conservative() {
        assert_eq!(
            event_role("message", "user", &json!({})),
            Some(TurnRole::User)
        );
        assert_eq!(
            event_role("message", "message", &json!({"role": "assistant"})),
            Some(TurnRole::Assistant)
        );
        assert_eq!(
            event_role("message", "toolResult", &json!({"role": "toolResult"})),
            Some(TurnRole::Tool)
        );
        assert_eq!(event_role("model_change", "model_change", &json!({})), None);
        // Claude Code tool results arrive as user-role messages.
        let claude_result = json!({"message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": "ok"}
        ]}});
        assert_eq!(
            event_role("message", "user", &claude_result),
            Some(TurnRole::Tool)
        );
        assert_eq!(extract_event_text(&claude_result), Some("ok".into()));
        // Codex function_call_output has no role.
        let codex_output = json!({"payload": {"type": "function_call_output", "output": "done"}});
        assert_eq!(
            event_role(
                "tool_result",
                "response_item/function_call_output",
                &codex_output
            ),
            Some(TurnRole::Tool)
        );
        assert_eq!(extract_event_text(&codex_output), Some("done".into()));
    }
}
