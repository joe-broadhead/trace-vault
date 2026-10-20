//! Source discovery, safe readers, and the ingestion pipeline.

pub mod config;
pub mod discover;
pub mod jsonl;
pub mod pipeline;
pub mod reproject;
pub mod sqlite_snap;
pub mod zstd_jsonl;

pub use config::{provider_roots, IngestConfig};
pub use discover::discover_sources;
pub use pipeline::{ingest, IngestOutcome};
pub use reproject::{reproject_compare, ReprojectReport};
