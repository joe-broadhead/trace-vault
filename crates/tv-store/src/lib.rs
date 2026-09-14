//! Transactional SQLite vault store.

pub mod blob;
pub mod context_pack;
pub mod derive;
pub mod export;
pub mod migrate;
pub mod ops;
pub mod query;
pub mod schema;
pub mod security;
pub mod vault;
pub mod verify;

pub use blob::BlobStore;
pub use derive::{DeriveStats, DERIVATION_VERSION};
pub use export::ExportManifest;
pub use migrate::migrate;
pub use security::{confine_path, decrypt_blob, encrypt_blob, is_hostile_path};
pub use vault::{OpenOptions, Vault, VaultStatus};
pub use verify::VerifyReport;
