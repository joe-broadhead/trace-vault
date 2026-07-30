use crate::hash::ContentHash;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Canonical emission produced by adapters; written only through the store API.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CanonicalEmission {
    pub entity: CanonicalEntity,
    pub raw_record_id: String,
    pub confidence: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanonicalEntity {
    Session(SessionEntity),
    Event(EventEntity),
    Edge(EdgeEntity),
    ToolExecution(ToolExecutionEntity),
    Occurrence(OccurrenceEntity),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionEntity {
    pub id: String,
    pub provider: String,
    pub native_session_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub metadata: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventEntity {
    pub id: String,
    pub session_id: String,
    pub sequence: Option<i64>,
    pub event_type: String,
    pub native_type: String,
    pub occurred_at: Option<String>,
    pub content_hash: ContentHash,
    pub payload: Value,
    pub parent_event_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EdgeEntity {
    pub id: String,
    pub from_id: String,
    pub to_id: String,
    pub edge_type: String,
    pub evidence: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolExecutionEntity {
    pub id: String,
    pub session_id: String,
    pub call_event_id: Option<String>,
    pub result_event_id: Option<String>,
    pub tool_name: Option<String>,
    pub status: String,
    pub metadata: Value,
}

/// An observation of an (possibly already-known) native event in a new context.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OccurrenceEntity {
    pub id: String,
    pub canonical_event_id: String,
    pub raw_record_id: String,
    pub context: String,
    pub is_copied_ancestry: bool,
}
