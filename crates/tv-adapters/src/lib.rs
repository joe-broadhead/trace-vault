//! Provider adapter SDK and conformance harness.

pub mod capability;
pub mod conformance;
pub mod providers;
pub mod reference;
pub mod registry;
pub mod sdk;

pub use reference::quarantine_record;
pub use sdk::{AdapterContext, JsonlLine};
