//! Raw records: the exact native bytes, their hash and where they came from.

use crate::hash::ContentHash;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ParseState {
    Complete,
    Partial,
    Unknown,
    Excluded,
    Quarantined,
    Failed,
}

/// Exact source coordinates for a raw observation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProvenanceCoordinate {
    pub installation_id: String,
    pub source_id: String,
    /// e.g. `byte:0-120`, `rowid:42`, `seq:7`
    pub coordinate: String,
    pub snapshot_id: Option<String>,
    pub native_id: Option<String>,
    pub schema_fingerprint: Option<String>,
    pub parser_version: String,
    pub ingest_run_id: String,
}

/// Immutable native record envelope (mandatory for all adapters).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawRecordEnvelope {
    pub content_hash: ContentHash,
    pub payload: RawPayload,
    pub native_type: String,
    pub observed_at: String,
    pub coordinate: ProvenanceCoordinate,
    pub parse_state: ParseState,
    pub parse_reason: Option<String>,
    /// Full native JSON if small enough; otherwise blob-referenced.
    pub native_json: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawPayload {
    Inline {
        bytes_b64: String,
        encoding: String,
    },
    Blob {
        hash: ContentHash,
        size_bytes: u64,
        compression: Option<String>,
    },
}

impl RawPayload {
    pub fn inline_utf8(bytes: &[u8]) -> Self {
        Self::Inline {
            bytes_b64: hex::encode(bytes),
            encoding: "hex".into(),
        }
    }

    pub fn decode_inline(&self) -> Option<Vec<u8>> {
        match self {
            Self::Inline {
                bytes_b64,
                encoding,
            } if encoding == "hex" => hex::decode(bytes_b64).ok(),
            _ => None,
        }
    }
}
