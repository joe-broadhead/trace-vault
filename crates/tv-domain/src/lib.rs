//! Canonical domain contracts for trace-vault.
//!
//! Layer model:
//! 1. Source — installations, source objects, snapshots, cursors, runs
//! 2. Raw — immutable native records and content-addressed blobs
//! 3. Canonical — sessions, branches, events, edges, tools, provenance
//! 4. Derived — turns, aggregates, search (rebuildable; not M1 product focus)

pub mod canonical;
pub mod context_pack;
pub mod encoding;
pub mod error;
pub mod hash;
pub mod ids;
pub mod raw;
pub mod source;
pub mod time;

pub use canonical::*;
pub use context_pack::*;
pub use encoding::*;
pub use error::*;
pub use hash::*;
pub use ids::*;
pub use raw::*;
pub use source::*;
pub use time::*;

/// Schema / contract version embedded in vault metadata.
pub const CONTRACT_VERSION: &str = "0.3.1";
/// Cross-repo Context Pack contract version. Canonical schema:
/// `docs/contracts/context-pack.v1.schema.json`. Breaking changes bump the
/// major and are a deliberate release decision; see
/// `docs/adr/0010-context-pack-contract.md`.
pub const CONTEXT_PACK_VERSION: &str = "1";
/// User-version applied by migrations (monotonic integer).
pub const SCHEMA_USER_VERSION: i32 = 4;
/// Parser/SDK interface version adapters declare against.
pub const ADAPTER_API_VERSION: &str = "0.1.0";
