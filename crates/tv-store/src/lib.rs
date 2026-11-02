//! Transactional SQLite vault store.

pub mod blob;
pub mod context_pack;
pub mod crypto;
pub mod derive;
pub mod export;
pub mod keys;
pub mod migrate;
pub mod ops;
pub mod query;
pub mod redact;
pub mod schema;
pub mod security;
pub mod sqlite_rows;
#[cfg(test)]
pub(crate) mod test_support;
pub mod vault;
pub mod verify;

pub use derive::DERIVATION_VERSION;
pub use migrate::migrate;
pub use security::{confine_path, is_hostile_path};
pub use vault::Vault;
