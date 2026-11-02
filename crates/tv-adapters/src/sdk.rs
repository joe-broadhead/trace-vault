//! The adapter contract: what a provider adapter receives and must return.

use crate::capability::CapabilityManifest;
use std::path::PathBuf;
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::RawRecordEnvelope;
use tv_domain::source::{SourceCursor, SourceObject};

/// An adapter could not read or parse its input.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("{0}")]
    Message(String),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// What an adapter is reading: the source, the run, and the file to open
/// (a snapshot for SQLite, never the live database).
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

/// A provider adapter: turns one provider's native records into raw records
/// and canonical emissions. Adapters never write; the vault commits what they
/// return.
pub trait Adapter: Send + Sync {
    /// Provider id, e.g. `claude-code`.
    fn name(&self) -> &str;
    /// Version of this adapter's parsing, recorded on every raw record. Bump
    /// it when the emitted rows change.
    fn parser_version(&self) -> &str;
    /// What this adapter reads and which rows it emits.
    fn capabilities(&self) -> CapabilityManifest;
    /// A fingerprint of the native schema, recorded on the source and on
    /// each raw record so evidence shows which schema it was read under.
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError>;

    /// Parse one JSONL line. The raw record must carry the line's exact bytes;
    /// a line that cannot be parsed becomes a quarantined raw record, not an
    /// error.
    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError>;

    /// Read up to `limit` rows from a SQLite snapshot after `cursor`, and
    /// return them with the cursor to commit with them.
    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError>;
}
