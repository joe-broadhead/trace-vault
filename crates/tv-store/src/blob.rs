use rusqlite::Connection;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::time::now_utc;

#[derive(Debug, thiserror::Error)]
pub enum BlobError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("integrity: expected {expected} got {actual}")]
    Integrity { expected: String, actual: String },
    #[error("missing blob {0}")]
    Missing(String),
}

pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, BlobError> {
        let root = root.as_ref().join("blobs");
        fs::create_dir_all(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
        }
        Ok(Self { root })
    }

    pub fn put(
        &self,
        conn: &Connection,
        bytes: &[u8],
        compress: bool,
    ) -> Result<ContentHash, BlobError> {
        let hash = ContentHash::sha256_bytes(bytes);
        let (stored, compression) = if compress && bytes.len() > 256 {
            (zstd::encode_all(bytes, 3)?, Some("zstd".to_string()))
        } else {
            (bytes.to_vec(), None)
        };
        let rel = format!("{}/{}", &hash.hex[..2], &hash.hex);
        let path = self.root.join(&rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if !path.exists() {
            let mut f = fs::File::create(&path)?;
            f.write_all(&stored)?;
            f.sync_all()?;
        }
        // verify
        let on_disk = fs::read(&path)?;
        let decoded = match compression.as_deref() {
            Some("zstd") => zstd::decode_all(on_disk.as_slice())?,
            _ => on_disk,
        };
        let actual = ContentHash::sha256_bytes(&decoded);
        if actual.hex != hash.hex {
            return Err(BlobError::Integrity {
                expected: hash.hex.clone(),
                actual: actual.hex,
            });
        }
        conn.execute(
            "INSERT OR IGNORE INTO blobs(hash_algo, hash_hex, size_bytes, compression, path, created_at)
             VALUES ('sha256', ?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                hash.hex,
                bytes.len() as i64,
                compression,
                rel,
                now_utc().to_rfc3339()
            ],
        )?;
        Ok(hash)
    }

    pub fn get(&self, conn: &Connection, hash: &ContentHash) -> Result<Vec<u8>, BlobError> {
        let (path, compression): (String, Option<String>) = conn
            .query_row(
                "SELECT path, compression FROM blobs WHERE hash_algo = ?1 AND hash_hex = ?2",
                rusqlite::params![hash_algo_str(hash.algo), hash.hex],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| BlobError::Missing(hash.hex.clone()))?;
        let on_disk = fs::read(self.root.join(path))?;
        let bytes = match compression.as_deref() {
            Some("zstd") => zstd::decode_all(on_disk.as_slice())?,
            _ => on_disk,
        };
        if !hash.verify(&bytes) {
            return Err(BlobError::Integrity {
                expected: hash.hex.clone(),
                actual: ContentHash::sha256_bytes(&bytes).hex,
            });
        }
        Ok(bytes)
    }

    /// Enumerate unreferenced blob catalog rows (parsed `RawPayload::Blob` liveness only).
    /// Callers must delete via the confined blob-deletion outbox (audit re-P0-5).
    pub fn unreferenced_blobs(
        &self,
        conn: &Connection,
    ) -> Result<Vec<(String, String)>, BlobError> {
        use tv_domain::raw::RawPayload;
        let mut live = std::collections::HashSet::new();
        {
            let mut stmt = conn
                .prepare("SELECT payload_json FROM raw_records WHERE payload_json IS NOT NULL")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for row in rows {
                let pj = row?;
                if let Ok(RawPayload::Blob { hash, .. }) = serde_json::from_str::<RawPayload>(&pj) {
                    live.insert(hash.hex);
                }
            }
        }
        let mut stmt = conn.prepare("SELECT hash_hex, path FROM blobs")?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|x| x.ok())
            .filter(|(hex, _)| !live.contains(hex))
            .collect();
        Ok(rows)
    }

    /// Deprecated path: do not remove files here. Prefer `Vault::gc` outbox.
    pub fn gc_unreferenced(&self, conn: &Connection) -> Result<u64, BlobError> {
        // Count-only for API compatibility — no filesystem mutation (re-P0-5).
        Ok(self.unreferenced_blobs(conn)?.len() as u64)
    }
}

fn hash_algo_str(a: HashAlgo) -> &'static str {
    match a {
        HashAlgo::Sha256 => "sha256",
        HashAlgo::Blake3 => "blake3",
    }
}
