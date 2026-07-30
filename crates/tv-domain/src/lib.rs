//! Canonical domain contracts for trace-vault.
//!
//! Layer model:
//! 1. Source — installations, source objects, snapshots, cursors, runs
//! 2. Raw — immutable native records and content-addressed blobs
//! 3. Canonical — sessions, branches, events, edges, tools, provenance
//! 4. Derived — turns, aggregates, search (rebuildable; not M1 product focus)

pub mod canonical;
pub mod encoding;
pub mod error;
pub mod hash;
pub mod ids;
pub mod raw;
pub mod source;
pub mod time;

pub use canonical::*;
pub use encoding::*;
pub use error::*;
pub use hash::*;
pub use ids::*;
pub use raw::*;
pub use source::*;
pub use time::*;

/// Schema / contract version embedded in vault metadata.
pub const CONTRACT_VERSION: &str = "0.2.0";
/// User-version applied by migrations (monotonic integer).
pub const SCHEMA_USER_VERSION: i32 = 2;
/// Parser/SDK interface version adapters declare against.
pub const ADAPTER_API_VERSION: &str = "0.1.0";
