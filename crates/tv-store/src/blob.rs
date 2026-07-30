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

    /// Remove blobs not referenced by raw_records payload or blobs table usage.
    pub fn gc_unreferenced(&self, conn: &Connection) -> Result<u64, BlobError> {
        // Conservative: only remove blob files whose hash is not in blobs table
        // and not referenced. For M1: delete blob rows with zero references from raw_records.
        let mut stmt = conn.prepare(
            "SELECT b.hash_hex, b.path FROM blobs b
             WHERE NOT EXISTS (
               SELECT 1 FROM raw_records r
               WHERE r.payload_json LIKE '%' || b.hash_hex || '%'
             )",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|x| x.ok())
            .collect();
        let mut removed = 0u64;
        for (hex, rel) in rows {
            let path = self.root.join(&rel);
            if path.exists() {
                fs::remove_file(path)?;
            }
            conn.execute("DELETE FROM blobs WHERE hash_hex = ?1", [&hex])?;
            removed += 1;
        }
        Ok(removed)
    }
}

fn hash_algo_str(a: HashAlgo) -> &'static str {
    match a {
        HashAlgo::Sha256 => "sha256",
        HashAlgo::Blake3 => "blake3",
    }
}
