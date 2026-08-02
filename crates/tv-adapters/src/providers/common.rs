//! Shared helpers for provider adapters.

use crate::sdk::{AdapterContext, JsonlLine};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tv_domain::canonical::{
    CanonicalEmission, CanonicalEntity, EventEntity, SessionEntity, ToolExecutionEntity,
};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::time::now_utc;

/// Per-source last-seen native session id for JSONL adapters that emit session
/// establishment on one line and subsequent messages without repeating it
/// (Pi / Codex file session context — audit re-P1).
fn file_session_map() -> &'static Mutex<HashMap<String, String>> {
    static FILE_SESSION_CTX: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    FILE_SESSION_CTX.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remember native session for a source path / source id.
pub fn remember_file_session(source_key: &str, native_session: &str) {
    if native_session.is_empty() || native_session == "default" {
        return;
    }
    if let Ok(mut m) = file_session_map().lock() {
        m.insert(source_key.to_string(), native_session.to_string());
    }
}

/// Last native session remembered for this source, if any.
pub fn recall_file_session(source_key: &str) -> Option<String> {
    file_session_map()
        .lock()
        .ok()
        .and_then(|m| m.get(source_key).cloned())
}

pub fn file_session_key(ctx: &AdapterContext) -> String {
    // Prefer source.id (stable) + source.path so resume after process restart
    // matches the key used when persisting #sess: on the cursor fingerprint.
    format!("{}:{}", ctx.source.id, ctx.source.path.display())
}

/// Append generation suffix to a SQLite physical coordinate (audit re-P1-1).
pub fn rowid_coord(table: &str, rowid: i64, generation: u64) -> String {
    let g = generation.max(1);
    format!("{table}:rowid:{rowid}:g{g}")
}

/// Session IDs are installation-scoped so the same native id on two machines does not collide.
pub fn session_id(installation_id: &str, provider: &str, native: &str) -> String {
    DeterministicId::from_parts("sess", &[installation_id, provider, native]).into_string()
}

pub fn occurrence_id(canonical_event_id: &str, raw_record_id: &str) -> String {
    DeterministicId::from_parts("occ", &[canonical_event_id, raw_record_id]).into_string()
}

pub fn emit_occurrence(
    raw_id: &str,
    canonical_event_id: &str,
    context: &str,
    is_copied_ancestry: bool,
) -> CanonicalEmission {
    CanonicalEmission {
        raw_record_id: raw_id.into(),
        confidence: 1.0,
        entity: CanonicalEntity::Occurrence(tv_domain::canonical::OccurrenceEntity {
            id: occurrence_id(canonical_event_id, raw_id),
            canonical_event_id: canonical_event_id.into(),
            raw_record_id: raw_id.into(),
            context: context.into(),
            is_copied_ancestry,
        }),
    }
}

pub fn event_id(session: &str, parts: &[&str]) -> String {
    let mut v = vec![session];
    v.extend_from_slice(parts);
    DeterministicId::from_parts("evt", &v).into_string()
}

pub fn tool_id(session: &str, call_id: &str) -> String {
    DeterministicId::from_parts("tool", &[session, call_id]).into_string()
}

/// Pair call/result when session resolution may drift mid-file (Codex rollouts).
/// Native `call_id` is unique enough within an installation+provider.
pub fn tool_id_by_call(installation_id: &str, provider: &str, call_id: &str) -> String {
    DeterministicId::from_parts("tool", &[installation_id, provider, call_id]).into_string()
}

#[allow(clippy::too_many_arguments)]
pub fn raw_envelope(
    ctx: &AdapterContext,
    content_hash: ContentHash,
    bytes: &[u8],
    coordinate: String,
    native_type: &str,
    native_id: Option<String>,
    parse_state: ParseState,
    parse_reason: Option<String>,
    native_json: Option<Value>,
    schema_fp: Option<String>,
    parser_version: &str,
) -> (String, RawRecordEnvelope) {
    let raw_id = tv_domain::ids::raw_record_id(
        &ctx.installation_id,
        &ctx.source.id,
        &coordinate,
        &content_hash,
    )
    .into_string();
    let env = RawRecordEnvelope {
        content_hash,
        payload: RawPayload::inline_utf8(bytes),
        native_type: native_type.into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: ctx.installation_id.clone(),
            source_id: ctx.source.id.clone(),
            coordinate,
            snapshot_id: None,
            native_id,
            schema_fingerprint: schema_fp,
            parser_version: parser_version.into(),
            ingest_run_id: ctx.ingest_run_id.clone(),
        },
        parse_state,
        parse_reason,
        native_json,
    };
    (raw_id, env)
}

pub fn emit_session(
    raw_id: &str,
    provider: &str,
    sid: &str,
    native_session_id: Option<String>,
    parent: Option<String>,
    meta: Value,
) -> CanonicalEmission {
    CanonicalEmission {
        raw_record_id: raw_id.into(),
        confidence: 1.0,
        entity: CanonicalEntity::Session(SessionEntity {
            id: sid.into(),
            provider: provider.into(),
            native_session_id,
            parent_session_id: parent,
            started_at: None,
            ended_at: None,
            metadata: meta,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn emit_event(
    raw_id: &str,
    eid: &str,
    sid: &str,
    sequence: Option<i64>,
    event_type: &str,
    native_type: &str,
    occurred_at: Option<String>,
    content_hash: ContentHash,
    payload: Value,
    parent_event_id: Option<String>,
) -> CanonicalEmission {
    CanonicalEmission {
        raw_record_id: raw_id.into(),
        confidence: 1.0,
        entity: CanonicalEntity::Event(EventEntity {
            id: eid.into(),
            session_id: sid.into(),
            sequence,
            event_type: event_type.into(),
            native_type: native_type.into(),
            occurred_at,
            content_hash,
            payload,
            parent_event_id,
        }),
    }
}

/// Convenience: event emission + occurrence for this physical observation.
#[allow(clippy::too_many_arguments)]
pub fn emit_event_with_occurrence(
    raw_id: &str,
    eid: &str,
    sid: &str,
    sequence: Option<i64>,
    event_type: &str,
    native_type: &str,
    occurred_at: Option<String>,
    content_hash: ContentHash,
    payload: Value,
    parent_event_id: Option<String>,
    context: &str,
) -> Vec<CanonicalEmission> {
    vec![
        emit_event(
            raw_id,
            eid,
            sid,
            sequence,
            event_type,
            native_type,
            occurred_at,
            content_hash,
            payload,
            parent_event_id,
        ),
        emit_occurrence(raw_id, eid, context, false),
    ]
}

#[allow(clippy::too_many_arguments)]
pub fn emit_tool(
    raw_id: &str,
    tid: &str,
    sid: &str,
    call_event: Option<String>,
    result_event: Option<String>,
    tool_name: Option<String>,
    status: &str,
    meta: Value,
) -> CanonicalEmission {
    CanonicalEmission {
        raw_record_id: raw_id.into(),
        confidence: 1.0,
        entity: CanonicalEntity::ToolExecution(ToolExecutionEntity {
            id: tid.into(),
            session_id: sid.into(),
            call_event_id: call_event,
            result_event_id: result_event,
            tool_name,
            status: status.into(),
            metadata: meta,
        }),
    }
}

pub fn parse_jsonl_value(line: &JsonlLine) -> Result<Value, String> {
    serde_json::from_slice(&line.line_bytes).map_err(|e| e.to_string())
}

pub fn str_field(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(s) = x.as_str() {
                return Some(s.to_string());
            }
            if let Some(n) = x.as_i64() {
                return Some(n.to_string());
            }
        }
    }
    None
}

pub fn jsonl_base(
    ctx: &AdapterContext,
    line: &JsonlLine,
    provider: &str,
    schema_fp: &str,
    parser_version: &str,
    map: impl FnOnce(
        &Value,
        &str,
        &str,
    ) -> (
        String,
        ParseState,
        Option<String>,
        Option<String>,
        Vec<CanonicalEmission>,
    ),
) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), crate::sdk::AdapterError> {
    // Include source generation so same byte range after file rotation/replace
    // is a distinct physical observation (audit P0-3).
    let gen = ctx.source.generation.max(1);
    let coord = format!("byte:{}-{}:g{}", line.byte_start, line.byte_end, gen);
    match parse_jsonl_value(line) {
        Ok(v) => {
            let (native_type, state, reason, native_id, emissions) =
                map(&v, &line.content_hash.hex, provider);
            let (raw_id, mut env) = raw_envelope(
                ctx,
                line.content_hash.clone(),
                &line.line_bytes,
                coord,
                &native_type,
                native_id,
                state,
                reason,
                Some(v),
                Some(schema_fp.into()),
                parser_version,
            );
            // Rewrite raw ids; assign source-order sequence from byte offset when
            // adapters leave sequence null (audit re-P1-4 turn ordering).
            let seq = line.byte_start as i64;
            let emissions: Vec<_> = emissions
                .into_iter()
                .map(|mut e| {
                    e.raw_record_id = raw_id.clone();
                    if let CanonicalEntity::Event(ref mut ev) = e.entity {
                        if ev.sequence.is_none() {
                            ev.sequence = Some(seq);
                        }
                    }
                    e
                })
                .collect();
            let _ = &mut env;
            Ok((env, emissions))
        }
        Err(e) => {
            let (_id, env) = raw_envelope(
                ctx,
                line.content_hash.clone(),
                &line.line_bytes,
                coord,
                "malformed",
                None,
                ParseState::Quarantined,
                Some(e),
                None,
                Some(schema_fp.into()),
                parser_version,
            );
            Ok((env, vec![]))
        }
    }
}

pub fn empty_sqlite(
    cursor: &tv_domain::source::SourceCursor,
) -> (
    Vec<RawRecordEnvelope>,
    Vec<CanonicalEmission>,
    tv_domain::source::SourceCursor,
) {
    (vec![], vec![], cursor.clone())
}

pub fn not_jsonl() -> crate::sdk::AdapterError {
    crate::sdk::AdapterError::Message("this adapter does not read jsonl".into())
}

#[allow(dead_code)]
pub fn _json_unit() -> Value {
    json!({})
}

#[cfg(test)]
mod tool_id_tests {
    use super::*;

    #[test]
    fn tool_id_by_call_ignores_session_drift() {
        let a = tool_id_by_call("inst1", "codex", "call_abc");
        let b = tool_id_by_call("inst1", "codex", "call_abc");
        assert_eq!(a, b);
        // Different from session-scoped tool_id with drifting sessions
        let s1 = tool_id("sess_one", "call_abc");
        let s2 = tool_id("sess_two", "call_abc");
        assert_ne!(s1, s2);
        assert_ne!(a, s1);
    }
}
