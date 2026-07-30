use crate::ids::DeterministicId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installation {
    pub id: String,
    pub fingerprint: String,
    pub hostname: Option<String>,
    pub username: Option<String>,
    pub roots: Vec<PathBuf>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    JsonlFile,
    SqliteDb,
    Directory,
    Archive,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceObject {
    pub id: String,
    pub installation_id: String,
    pub provider: String,
    pub kind: SourceKind,
    pub path: PathBuf,
    /// Portable path form (home/tilde-relative when possible).
    pub portable_path: String,
    pub schema_fingerprint: Option<String>,
    pub generation: u64,
    pub size_bytes: Option<u64>,
    pub mtime_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryDecision {
    Included,
    Skipped,
    Rejected,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiscoveryResult {
    pub source: Option<SourceObject>,
    pub decision: DiscoveryDecision,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SourceCursor {
    /// Opaque cursor payload (byte offset, rowid, etc.).
    pub position: String,
    pub generation: u64,
    pub content_fingerprint: Option<String>,
}

impl SourceCursor {
    pub fn start() -> Self {
        // Generation starts at 1 so the first file replacement becomes g2
        // (avoids aliasing initial scan and first rewrite both as g1).
        Self {
            position: "0".into(),
            generation: 1,
            content_fingerprint: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Pending,
    Running,
    Completed,
    /// At least one source succeeded and at least one failed without silent skip.
    CompletedWithErrors,
    Failed,
    Canceled,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct IngestStats {
    pub observed: u64,
    pub inserted: u64,
    pub previously_seen: u64,
    pub normalized: u64,
    pub partial: u64,
    pub unknown: u64,
    pub excluded: u64,
    pub quarantined: u64,
    pub failed: u64,
}

impl IngestStats {
    pub fn merge(&mut self, other: &IngestStats) {
        self.observed += other.observed;
        self.inserted += other.inserted;
        self.previously_seen += other.previously_seen;
        self.normalized += other.normalized;
        self.partial += other.partial;
        self.unknown += other.unknown;
        self.excluded += other.excluded;
        self.quarantined += other.quarantined;
        self.failed += other.failed;
    }
}

/// Helper used by install fingerprinting.
pub fn path_portable(path: &std::path::Path) -> String {
    if let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()) {
        if let Ok(stripped) = path.strip_prefix(&home) {
            return format!("~/{}", stripped.display());
        }
    }
    path.display().to_string()
}

// directories used only for portable paths; avoid hard dep on directories in domain if possible.
// Keep thin wrapper.
mod directories {
    pub struct BaseDirs;
    impl BaseDirs {
        pub fn new() -> Option<Self> {
            Some(Self)
        }
        pub fn home_dir(&self) -> &std::path::Path {
            // Lazy static home via env
            use std::sync::OnceLock;
            static HOME: OnceLock<std::path::PathBuf> = OnceLock::new();
            HOME.get_or_init(|| {
                std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| std::path::PathBuf::from("/"))
            })
            .as_path()
        }
    }
}

/// Build an installation record. Identity should be overridden with a vault-persisted
/// stable UUID (`Vault::ensure_install_uuid`) — roots/order must not define identity.
pub fn make_installation(roots: Vec<PathBuf>) -> Installation {
    let hostname = hostname_best_effort();
    let username = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("USERNAME").ok());
    // Fingerprint is observational metadata only (not identity).
    let mut parts: Vec<String> = vec![
        hostname.clone().unwrap_or_default(),
        username.clone().unwrap_or_default(),
    ];
    let mut portable_roots: Vec<String> = roots.iter().map(|r| path_portable(r)).collect();
    portable_roots.sort(); // order-independent observational fingerprint
    parts.extend(portable_roots);
    // Deterministic fallback id for unit tests without a vault; production ingest
    // always overwrites with vault-persisted install_uuid (root-order independent).
    let fallback = crate::ids::installation_id(&["stable-machine-placeholder"]);
    Installation {
        id: fallback.into_string(),
        fingerprint: parts.join("|"),
        hostname,
        username,
        roots,
        created_at: crate::time::now_utc().to_rfc3339(),
    }
}

fn hostname_best_effort() -> Option<String> {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
        })
}

// silence unused import
#[allow(dead_code)]
fn _use_id() -> DeterministicId {
    DeterministicId::from_parts("x", &["y"])
}
