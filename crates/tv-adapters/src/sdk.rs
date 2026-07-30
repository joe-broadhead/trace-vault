use crate::capability::CapabilityManifest;
use std::path::PathBuf;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::RawRecordEnvelope;
use tv_domain::source::{SourceCursor, SourceObject};

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("{0}")]
    Message(String),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug)]
pub struct AdapterContext {
    pub installation_id: String,
    pub source: SourceObject,
    pub ingest_run_id: String,
    pub parser_version: String,
    pub read_path: PathBuf,
}

/// Normalized JSONL line input (keeps adapters free of ingest crate deps).
#[derive(Clone, Debug)]
pub struct JsonlLine {
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_bytes: Vec<u8>,
    pub content_hash: ContentHash,
}

pub trait Adapter: Send + Sync {
    fn name(&self) -> &str;
    fn parser_version(&self) -> &str;
    fn capabilities(&self) -> CapabilityManifest;
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError>;

    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError>;

    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError>;
}
