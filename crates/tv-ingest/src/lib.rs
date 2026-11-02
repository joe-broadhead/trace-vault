//! Source discovery, safe readers, and the ingestion pipeline.

pub mod config;
pub mod discover;
pub mod jsonl;
pub mod pipeline;
pub mod reproject;
pub mod sqlite_rows;
pub mod sqlite_snap;
pub mod zstd_jsonl;

pub use config::walk_root_refusal;
pub use config::{
    bind_dsh_roots, machine_roots_in, provider_roots, refresh_roots, IngestConfig, MachineRoot,
    MachineRoots, MachineRootsOpts, RefusedRoot, RootOrigin, ENROLLABLE_PROVIDERS,
};
pub use discover::discover_sources;
pub use pipeline::{ingest, IngestOutcome};
pub use reproject::{reproject_compare, ReprojectReport};
