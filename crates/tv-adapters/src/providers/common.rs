//! Shared helpers for provider adapters.

use crate::sdk::{AdapterContext, AdapterError, JsonlLine};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use tv_domain::canonical::{
    CanonicalEmission, CanonicalEntity, EdgeEntity, EventEntity, SessionEntity, ToolExecutionEntity,
};
use tv_domain::context_pack::{split_handoff_marker, HandoffMarker};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::time::now_utc;

/// Per-source last-seen native session id for JSONL adapters (Pi, Codex) whose
/// files establish the session on one line and then write messages without
/// repeating it. Without it those messages would land in a fallback session.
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

/// SQLite physical coordinate with the source generation appended, so a row
/// read from a replaced database file is a new observation, not a duplicate of
/// the same rowid in the old file.
pub fn rowid_coord(table: &str, rowid: i64, generation: u64) -> String {
    let g = generation.max(1);
    format!("{table}:rowid:{rowid}:g{g}")
}

/// Unix seconds as RFC3339 UTC. A value `chrono` cannot represent stays decimal.
pub fn unix_time_string(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| seconds.to_string())
}

/// Unix milliseconds as RFC3339 UTC with millisecond precision. A value
/// `chrono` cannot represent stays decimal.
pub fn unix_millis_string(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_else(|| millis.to_string())
}

/// A provider time cell as RFC3339 UTC, or `None` when it holds no time.
///
/// A number from 1e9 to 1e12 is unix seconds and one from 1e12 to 1e14 is
/// unix milliseconds; other numbers are not clocks. Text in RFC3339 or SQLite
/// `YYYY-MM-DD HH:MM:SS[.fff]` (UTC) form is normalised. Other text is kept as
/// written, since it is still the provider's own time.
pub fn time_cell(value: rusqlite::types::ValueRef<'_>) -> Option<String> {
    use rusqlite::types::ValueRef;
    let clock = |n: f64| {
        if (1.0e12..1.0e14).contains(&n) {
            Some(unix_millis_string(n as i64))
        } else if (1.0e9..1.0e12).contains(&n) {
            Some(unix_time_string(n as i64))
        } else {
            None
        }
    };
    match value {
        ValueRef::Integer(n) => clock(n as f64),
        ValueRef::Real(n) => clock(n),
        ValueRef::Text(t) => {
            let text = String::from_utf8_lossy(t).trim().to_string();
            if text.is_empty() {
                return None;
            }
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&text) {
                return Some(
                    dt.with_timezone(&chrono::Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                );
            }
            if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S%.f") {
                return Some(
                    dt.and_utc()
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                );
            }
            Some(text)
        }
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

/// Set the start and end of a session emission. Any other entity is unchanged.
pub fn with_session_times(
    mut emission: CanonicalEmission,
    started_at: Option<String>,
    ended_at: Option<String>,
) -> CanonicalEmission {
    if let CanonicalEntity::Session(s) = &mut emission.entity {
        s.started_at = started_at;
        s.ended_at = ended_at;
    }
    emission
}

/// Session IDs are installation-scoped so the same native id on two machines does not collide.
pub fn session_id(installation_id: &str, provider: &str, native: &str) -> String {
    DeterministicId::from_parts("sess", &[installation_id, provider, native]).into_string()
}

/// JSONL sources whose first user-authored message was already read.
fn first_user_seen_set() -> &'static Mutex<HashSet<String>> {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Record whether the source at `source_key` ([`file_session_key`]) has
/// already read its first user-authored message. The pipeline sets this before
/// each read: `false` from byte 0, the persisted state when it resumes.
pub fn set_first_user_seen(source_key: &str, seen: bool) {
    if let Ok(mut set) = first_user_seen_set().lock() {
        if seen {
            set.insert(source_key.to_string());
        } else {
            set.remove(source_key);
        }
    }
}

/// Whether the source at `source_key` has read a user-authored message.
pub fn first_user_seen(source_key: &str) -> bool {
    first_user_seen_set()
        .lock()
        .map(|set| set.contains(source_key))
        .unwrap_or(true)
}

/// Mark the first user-authored message as read. True only for the first call.
fn claim_first_user(source_key: &str) -> bool {
    first_user_seen_set()
        .lock()
        .map(|mut set| set.insert(source_key.to_string()))
        .unwrap_or(false)
}

/// The handoff marker that opens a message, if any.
///
/// The marker must be the whole first line. Only whitespace may come before
/// it: a quote, a code fence, or any other text means the message is about a
/// marker, not a seed.
pub fn handoff_marker_at_start(text: &str) -> Option<HandoffMarker> {
    split_handoff_marker(text.trim_start()).map(|(marker, _)| marker)
}

/// The text a user-authored message starts with.
///
/// `content` is a string or an array of content blocks. An array that holds a
/// tool block (a call, a result, a request or a response) is not
/// user-authored and yields `None`. Otherwise the first block's text is the
/// start of the message, and a non-text first block yields `Some("")`.
pub fn message_leading_text(content: &Value) -> Option<&str> {
    match content {
        Value::String(s) => Some(s),
        Value::Array(blocks) => {
            let tool_block = blocks.iter().any(|b| {
                b.get("type")
                    .and_then(|t| t.as_str())
                    .is_some_and(|t| t.to_ascii_lowercase().contains("tool"))
            });
            if tool_block {
                return None;
            }
            let first = blocks.first()?;
            let ty = first.get("type").and_then(|t| t.as_str()).unwrap_or("text");
            if matches!(ty, "text" | "input_text") {
                Some(first.get("text").and_then(|t| t.as_str()).unwrap_or(""))
            } else {
                Some("")
            }
        }
        _ => None,
    }
}

/// User text of a `{type: "message", role: "user", content}` line, or the same
/// with `role` and `content` under `message` (Pi, Prime and OpenClaw session
/// files). A `toolResult` role is not user-authored.
pub fn typed_message_user_text(v: &Value) -> Option<&str> {
    if v.get("type").and_then(|t| t.as_str()) != Some("message") {
        return None;
    }
    let message = v.get("message").unwrap_or(v);
    if message.get("role").and_then(|r| r.as_str()) != Some("user") {
        return None;
    }
    message_leading_text(message.get("content")?)
}

/// JSONL: apply a marker only when it opens the first user-authored message
/// read from this source. `user_text` is `Some` when the line is a
/// user-authored message (role user, not a tool result, not a harness
/// injection) and holds the text it starts with.
///
/// A seeded native session starts its own file, so the first user-authored
/// message in a source is the seed prompt. A later message, tool output, or
/// file content that repeats the marker cannot forge lineage.
fn apply_jsonl_handoff(
    ctx: &AdapterContext,
    user_text: Option<&str>,
    emissions: &mut Vec<CanonicalEmission>,
) {
    let Some(text) = user_text else {
        return;
    };
    if !claim_first_user(&file_session_key(ctx)) {
        return;
    }
    if let Some(marker) = handoff_marker_at_start(text) {
        apply_handoff_marker(&marker, emissions);
    }
}

/// SQLite: apply a marker only when it opens the row's user-authored text and
/// `is_first` confirms the row is its session's first user-authored message.
/// `is_first` runs only when a marker is present. An error is not first.
pub fn apply_handoff_if_first(
    user_text: Option<&str>,
    is_first: impl FnOnce() -> Result<bool, AdapterError>,
    emissions: &mut Vec<CanonicalEmission>,
) {
    let Some(marker) = user_text.and_then(handoff_marker_at_start) else {
        return;
    };
    if is_first().unwrap_or(false) {
        apply_handoff_marker(&marker, emissions);
    }
}

/// Tag the most recently emitted session's metadata with the marker's logical
/// session id, and emit a canonical `handoff` edge from the origin session.
fn apply_handoff_marker(marker: &HandoffMarker, emissions: &mut Vec<CanonicalEmission>) {
    // The session this row belongs to is the most recently emitted one.
    let Some(session) = emissions
        .iter_mut()
        .rev()
        .find_map(|e| match &mut e.entity {
            CanonicalEntity::Session(s) => Some(s),
            _ => None,
        })
    else {
        return;
    };
    if let Some(ls) = &marker.logical_session_id {
        if let Value::Object(m) = &mut session.metadata {
            m.insert("logical_session_id".into(), json!(ls));
        }
    }
    let to = session.id.clone();
    // Inherit the row's raw id when the caller already set one (SQLite adapters);
    // JSONL adapters leave it empty here and `jsonl_base` fills it afterwards.
    let raw_record_id = emissions
        .iter()
        .rev()
        .find(|e| !e.raw_record_id.is_empty())
        .map(|e| e.raw_record_id.clone())
        .unwrap_or_default();
    let edge_id = DeterministicId::from_parts("edge", &[&marker.origin_session_id, &to, "handoff"])
        .into_string();
    emissions.push(CanonicalEmission {
        raw_record_id,
        confidence: 1.0,
        entity: CanonicalEntity::Edge(EdgeEntity {
            id: edge_id,
            from_id: marker.origin_session_id.clone(),
            to_id: to,
            edge_type: "handoff".into(),
            evidence: json!({
                "pack_id": marker.pack_id,
                "logical_session_id": marker.logical_session_id,
            }),
        }),
    });
}

/// Bits of the byte offset kept below the millisecond in [`time_ordered_sequence`].
const OFFSET_BITS: u32 = 21;

/// Event order key across files: the event's RFC 3339 time in milliseconds,
/// then its byte offset for events in the same millisecond. `None` when the
/// time is missing or outside 1970..2109; the byte offset then orders the
/// event. Only the low 21 bits of the offset are kept, so two events in one
/// millisecond that straddle a 2 MiB boundary of the file can swap.
pub fn time_ordered_sequence(timestamp: Option<&str>, byte_start: u64) -> Option<i64> {
    let ms = chrono::DateTime::parse_from_rfc3339(timestamp?)
        .ok()?
        .timestamp_millis();
    if ms <= 0 || ms >= 1 << (63 - OFFSET_BITS) {
        return None;
    }
    let offset = (byte_start & ((1 << OFFSET_BITS) - 1)) as i64;
    Some((ms << OFFSET_BITS) | offset)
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

fn parse_jsonl_value(line: &JsonlLine) -> Result<Value, String> {
    serde_json::from_slice(&line.line_bytes).map_err(|e| e.to_string())
}

/// Normalize one JSONL line. `user_text` returns the text a user-authored
/// message line starts with, and `None` for every other line; it decides where
/// a handoff marker counts (see [`apply_jsonl_handoff`]).
pub fn jsonl_base(
    ctx: &AdapterContext,
    line: &JsonlLine,
    provider: &str,
    schema_fp: &str,
    parser_version: &str,
    user_text: fn(&Value) -> Option<&str>,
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
    // is a distinct physical observation, not a duplicate of the old bytes.
    let gen = ctx.source.generation.max(1);
    let coord = format!("byte:{}-{}:g{}", line.byte_start, line.byte_end, gen);
    match parse_jsonl_value(line) {
        Ok(v) => {
            let (native_type, state, reason, native_id, mut emissions) =
                map(&v, &line.content_hash.hex, provider);
            // In-band handoff provenance: only the source's first user-authored
            // message may carry a marker.
            apply_jsonl_handoff(ctx, user_text(&v), &mut emissions);
            let (raw_id, env) = raw_envelope(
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
            // adapters leave sequence null, so turns keep the file's order.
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

/// A quarantined raw for a JSONL line the adapter could not normalize, or for
/// the stub that stands in for an oversized line.
pub fn quarantine_record(
    ctx: &AdapterContext,
    line: &JsonlLine,
    reason: String,
) -> RawRecordEnvelope {
    let gen = ctx.source.generation.max(1);
    let coord = format!("byte:{}-{}:g{gen}", line.byte_start, line.byte_end);
    RawRecordEnvelope {
        content_hash: line.content_hash.clone(),
        payload: RawPayload::inline_utf8(&line.line_bytes),
        native_type: "quarantine".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: ctx.installation_id.clone(),
            source_id: ctx.source.id.clone(),
            coordinate: coord,
            snapshot_id: None,
            native_id: None,
            schema_fingerprint: None,
            parser_version: ctx.parser_version.clone(),
            ingest_run_id: ctx.ingest_run_id.clone(),
        },
        parse_state: ParseState::Quarantined,
        parse_reason: Some(reason),
        native_json: None,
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

/// Open a SQLite database read-only. Callers point this at a snapshot, never
/// the live provider file.
pub fn open_ro(path: &std::path::Path) -> Result<Connection, AdapterError> {
    let uri = tv_domain::encoding::sqlite_file_uri(path);
    Ok(Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?)
}

pub fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// Shared sqlite_master table-set fingerprint: list table names, join with `,`,
/// sha256, take the first 16 hex chars, and prefix them with `prefix`.
pub fn table_set_fingerprint(conn: &Connection, prefix: &str) -> Result<String, AdapterError> {
    let mut tables = Vec::new();
    let mut stmt =
        conn.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for r in rows {
        tables.push(r?);
    }
    Ok(format!(
        "{prefix}:{}",
        &ContentHash::sha256_bytes(tables.join(",").as_bytes()).hex[..16]
    ))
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
