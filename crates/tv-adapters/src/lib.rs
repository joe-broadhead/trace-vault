//! Provider adapter SDK and conformance harness.

pub mod capability;
pub mod conformance;
pub mod providers;
pub mod reference;
pub mod registry;
pub mod sdk;

pub use capability::CapabilityManifest;
pub use providers::{
    ClaudeCodeAdapter, CodexAdapter, GrokAdapter, HermesAdapter, OpenClawAdapter, OpenCodeAdapter,
    PiAdapter, StarTraceAdapter,
};
pub use reference::{quarantine_record, ReferenceJsonlAdapter, ReferenceSqliteAdapter};
pub use sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
