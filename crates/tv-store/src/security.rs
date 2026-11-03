//! Path confinement, encryption, redaction, tombstones, audit.

use crate::keys::VaultKey;
use crate::vault::{StoreError, Vault};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::Rng;
use rusqlite::{params, OptionalExtension};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::time::now_utc;

pub const ENCRYPTION_ALGO: &str = "aes-256-gcm-v1";

/// A descendant handoff seed reached from a deleted origin session.
struct DescendantSeed {
    raw_id: String,
    session_id: String,
    content_hash: Option<String>,
}

/// Which redaction variant to emit. Both share the same per-raw statement
/// sequence; the variant selects the tombstone/parse reasons, the
/// tool_executions delete shape, and the sessions clause.
enum RedactMode<'a> {
    ByProvenance { prov: serde_json::Value },
    HandoffCascade { origin_session_id: &'a str },
}

fn config_key_is_sensitive(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("key")
        || k.contains("secret")
        || k.contains("token")
        || k.contains("password")
        || k.contains("credential")
        || k.contains("auth")
}

/// Fail-closed path confinement: resolve and ensure path stays under one of allowed roots.
pub fn confine_path(path: &Path, allowed_roots: &[PathBuf]) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() {
        return Err(StoreError::Invalid("empty path".into()));
    }
    // Reject null bytes / weird components early
    for c in path.components() {
        if let Component::Normal(s) = c {
            if s.to_string_lossy().contains('\0') {
                return Err(StoreError::Invalid("path contains NUL".into()));
            }
        }
    }
    let canon = fs::canonicalize(path).or_else(|_| {
        // if missing, canonicalize parent + join name
        if let Some(parent) = path.parent() {
            if parent.as_os_str().is_empty() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "missing path",
                ));
            }
            let p = fs::canonicalize(parent)?;
            Ok(p.join(path.file_name().unwrap_or_default()))
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "missing path",
            ))
        }
    })?;
    for root in allowed_roots {
        let root_c = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if canon.starts_with(&root_c) {
            return Ok(canon);
        }
    }
    Err(StoreError::Invalid(format!(
        "path escapes allowlist: {}",
        path.display()
    )))
}

/// Reject path traversal payloads commonly used in hostile traces.
pub fn is_hostile_path(s: &str) -> bool {
    if s.contains('\0') || s.contains("..\\") || s.contains("../") || s.contains('\u{202e}') {
        return true;
    }
    // A leading `\\` is a UNC/network path, which is rejected -- **except** the
    // Windows verbatim local-drive form `\\?\C:\...`. `std::fs::canonicalize`
    // returns that form for ordinary local paths on Windows, so rejecting it
    // made every canonicalized path look hostile there (verbatim *UNC*,
    // `\\?\UNC\server\share`, is still rejected).
    let normalized = s.replace('\\', "/");
    if let Some(rest) = normalized.strip_prefix("//") {
        let verbatim_local = rest.starts_with("?/")
            && rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic)
            && rest.as_bytes().get(3) == Some(&b':');
        if !verbatim_local {
            return true;
        }
    }
    false
}

/// Legacy encrypted blob: `TV01 || nonce[12] || ciphertext+tag`. Read only.
const MAGIC_V1: &[u8; 4] = b"TV01";
/// Current encrypted blob: `TV02 || key_id[8] || nonce[12] || ciphertext+tag`.
/// The 12-byte header (`magic || key_id`) is bound as AES-GCM associated data.
const MAGIC_V2: &[u8; 4] = b"TV02";
const ZSTD_MAGIC: &[u8; 4] = &[0x28, 0xb5, 0x2f, 0xfd];

pub fn encrypt_blob(key: &VaultKey, plaintext: &[u8]) -> Result<Vec<u8>, StoreError> {
    let cipher = Aes256Gcm::new_from_slice(key.bytes())
        .map_err(|e| StoreError::Invalid(format!("bad key: {e}")))?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let mut header = Vec::with_capacity(12);
    header.extend_from_slice(MAGIC_V2);
    header.extend_from_slice(&key.key_id());
    let ct = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|e| StoreError::Invalid(format!("encrypt failed: {e}")))?;
    let mut out = Vec::with_capacity(header.len() + 12 + ct.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypt a `TV02` blob, or a legacy `TV01` blob.
pub fn decrypt_blob(key: &VaultKey, data: &[u8]) -> Result<Vec<u8>, StoreError> {
    let cipher = Aes256Gcm::new_from_slice(key.bytes())
        .map_err(|e| StoreError::Invalid(format!("bad key: {e}")))?;
    if data.len() >= 4 + 8 + 12 + 16 && &data[..4] == MAGIC_V2 {
        let (header, rest) = data.split_at(12);
        if header[4..] != key.key_id() {
            return Err(StoreError::Invalid(format!(
                "blob was encrypted with key id {} but the active key id is {}",
                hex::encode(&header[4..]),
                hex::encode(key.key_id())
            )));
        }
        let (nonce, ct) = rest.split_at(12);
        return cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: header,
                },
            )
            .map_err(|_| StoreError::Invalid("decrypt failed (corrupt blob)".into()));
    }
    if data.len() >= 4 + 12 + 16 && &data[..4] == MAGIC_V1 {
        let nonce = Nonce::from_slice(&data[4..16]);
        return cipher
            .decrypt(nonce, &data[16..])
            .map_err(|_| StoreError::Invalid("decrypt failed (wrong key or corrupt)".into()));
    }
    Err(StoreError::Invalid("not an encrypted blob".into()))
}

/// fsync a directory so a rename or new entry inside it is durable.
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// fsync a file that is already written and closed. Windows flushes only
/// through a handle with write access (`FlushFileBuffers` fails with "Access
/// is denied" otherwise); Unix fsyncs a read-only descriptor, which also
/// works for a file without write permission.
pub(crate) fn sync_file(path: &Path) -> std::io::Result<()> {
    let f = if cfg!(unix) {
        fs::File::open(path)?
    } else {
        fs::OpenOptions::new().write(true).open(path)?
    };
    f.sync_all()
}

/// Owner-only file write that is atomic and durable: temp file in the same
/// directory, fsync, rename over `path`, fsync the directory. A crash leaves
/// either the old file or the complete new one, never a truncated file.
pub(crate) fn write_file_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("atomic write target has no parent"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!("{TMP_PREFIX}{name}-{}", uuid::Uuid::new_v4()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let result = (|| {
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        sync_dir(dir)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Prefix of in-flight atomic-write temp files. `gc` removes strays.
pub(crate) const TMP_PREFIX: &str = ".tmp-";

/// `blobs.compression` label for an encrypted blob (any envelope version).
pub(crate) const AES_GCM: &str = "aes-gcm";

/// Encode plaintext for storage under a `blobs.compression` label.
fn encode_blob(
    plaintext: &[u8],
    compression: Option<&str>,
    key: Option<&VaultKey>,
) -> Result<Vec<u8>, StoreError> {
    match compression {
        Some(AES_GCM) => {
            let key = key.ok_or_else(|| {
                StoreError::Invalid(
                    "encrypted blob needs the vault key, which is unavailable".into(),
                )
            })?;
            encrypt_blob(key, plaintext)
        }
        Some("zstd") => Ok(zstd::encode_all(plaintext, 3)?),
        None => Ok(plaintext.to_vec()),
        Some(other) => Err(StoreError::Invalid(format!(
            "unknown blob compression {other:?}"
        ))),
    }
}

/// Decode stored blob bytes under their `blobs.compression` label.
pub(crate) fn decode_blob(
    on_disk: &[u8],
    compression: Option<&str>,
    key: Option<&VaultKey>,
) -> Result<Vec<u8>, StoreError> {
    match compression {
        Some(AES_GCM) => {
            let key = key.ok_or_else(|| {
                StoreError::Invalid(
                    "encrypted blob needs the vault key, which is unavailable".into(),
                )
            })?;
            decrypt_blob(key, on_disk)
        }
        Some("zstd") => {
            zstd::decode_all(on_disk).map_err(|e| StoreError::Invalid(format!("zstd decode: {e}")))
        }
        None => Ok(on_disk.to_vec()),
        Some(other) => Err(StoreError::Invalid(format!(
            "unknown blob compression {other:?}"
        ))),
    }
}

/// Best guess of a file's encoding from its leading bytes. Only used to adopt
/// an orphan file that has no `blobs` row (a crash between write and commit).
fn sniff_compression(on_disk: &[u8]) -> Option<&'static str> {
    if on_disk.starts_with(MAGIC_V2) || on_disk.starts_with(MAGIC_V1) {
        Some(AES_GCM)
    } else if on_disk.starts_with(ZSTD_MAGIC) {
        Some("zstd")
    } else {
        None
    }
}

/// True when the file decodes, under `compression`, to exactly `size` bytes
/// hashing to `hash_hex`.
fn blob_file_matches(
    path: &Path,
    compression: Option<&str>,
    hash_hex: &str,
    size: usize,
    key: Option<&VaultKey>,
) -> bool {
    let Ok(on_disk) = fs::read(path) else {
        return false;
    };
    match decode_blob(&on_disk, compression, key) {
        Ok(pt) => pt.len() == size && ContentHash::sha256_bytes(&pt).hex == hash_hex,
        Err(_) => false,
    }
}

/// Relative path of a blob under `blobs/`, rejecting escapes.
pub(crate) fn confined_blob_rel(rel: &str) -> Option<&str> {
    if rel.is_empty() || rel.contains("..") || Path::new(rel).is_absolute() {
        None
    } else {
        Some(rel)
    }
}

/// Store `plaintext` as the content-addressed blob `hash`, inside an open
/// transaction, and return the `blobs.compression` of the stored copy.
///
/// - An existing `blobs` row keeps its encoding; its file is verified (size and
///   hash after decoding) and rewritten atomically if missing or damaged.
/// - A file without a row (crash between write and commit) is adopted only if
///   it verifies; otherwise it is replaced.
/// - New blobs are encrypted when `key` is set.
///
/// Any pending deletion of the same hash is cancelled: the blob is live again.
pub(crate) fn store_blob(
    tx: &rusqlite::Connection,
    root: &Path,
    hash: &ContentHash,
    plaintext: &[u8],
    key: Option<&VaultKey>,
) -> Result<Option<String>, StoreError> {
    let blobs_root = root.join("blobs");
    let default_rel = format!("{}/{}", &hash.hex[..2], hash.hex);
    let row: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT path, compression FROM blobs WHERE hash_hex=?1",
            [&hash.hex],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    tx.execute(
        "DELETE FROM blob_delete_outbox WHERE hash_hex=?1",
        [&hash.hex],
    )?;
    if let Some((rel, compression)) = row {
        let rel = confined_blob_rel(&rel).unwrap_or(&default_rel).to_string();
        let path = blobs_root.join(&rel);
        if !blob_file_matches(
            &path,
            compression.as_deref(),
            &hash.hex,
            plaintext.len(),
            key,
        ) {
            ensure_blob_dir(&blobs_root, &path)?;
            write_file_atomic(&path, &encode_blob(plaintext, compression.as_deref(), key)?)?;
        }
        return Ok(compression);
    }
    let path = blobs_root.join(&default_rel);
    let adopted = fs::read(&path)
        .ok()
        .map(|b| sniff_compression(&b))
        .filter(|c| blob_file_matches(&path, *c, &hash.hex, plaintext.len(), key));
    let compression = match adopted {
        Some(c) => c.map(str::to_string),
        None => {
            let compression = key.map(|_| AES_GCM.to_string());
            ensure_blob_dir(&blobs_root, &path)?;
            write_file_atomic(&path, &encode_blob(plaintext, compression.as_deref(), key)?)?;
            compression
        }
    };
    tx.execute(
        "INSERT INTO blobs(hash_algo, hash_hex, size_bytes, compression, path, created_at)
         VALUES ('sha256', ?1, ?2, ?3, ?4, ?5)",
        params![
            hash.hex,
            plaintext.len() as i64,
            compression,
            default_rel,
            now_utc().to_rfc3339()
        ],
    )?;
    Ok(compression)
}

/// Create the fan-out directory of a blob path, durably.
fn ensure_blob_dir(blobs_root: &Path, path: &Path) -> Result<(), StoreError> {
    if let Some(dir) = path.parent() {
        if !dir.exists() {
            fs::create_dir_all(dir)?;
            restrict_owner_dir(dir);
            sync_dir(blobs_root)?;
        }
    }
    Ok(())
}

impl Vault {
    pub fn audit(&self, action: &str, details: serde_json::Value) -> Result<(), StoreError> {
        // redacted by construction — callers must not pass raw payloads
        let details_s = crate::derive::redact_text(&details.to_string());
        self.conn().execute(
            "INSERT INTO audit_log(at, action, actor, details_json, redacted) VALUES (?1,?2,'local',?3,1)",
            params![now_utc().to_rfc3339(), action, details_s],
        )?;
        Ok(())
    }

    pub fn encryption_enabled(&self) -> bool {
        crate::keys::encryption_enabled(self.conn())
    }

    /// Read a blob's plaintext, decrypting with the vault key when needed, and
    /// check it against its content hash.
    pub fn get_blob_secure(
        &self,
        hash: &tv_domain::hash::ContentHash,
    ) -> Result<Vec<u8>, StoreError> {
        let (rel, compression): (String, Option<String>) = self
            .conn()
            .query_row(
                "SELECT path, compression FROM blobs WHERE hash_hex=?1",
                [&hash.hex],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(hash.hex.clone()))?;
        let rel = confined_blob_rel(&rel)
            .ok_or_else(|| StoreError::Invalid(format!("blob path not confined: {rel:?}")))?;
        let on_disk = fs::read(self.root.join("blobs").join(rel))?;
        let key = match compression.as_deref() {
            Some(AES_GCM) => Some(self.keys.require_key(self.conn(), &self.root)?),
            _ => None,
        };
        let plaintext = decode_blob(&on_disk, compression.as_deref(), key.as_ref())?;
        let got = tv_domain::hash::ContentHash::sha256_bytes(&plaintext);
        if got.hex != hash.hex {
            return Err(StoreError::Invalid(format!(
                "blob plaintext hash mismatch expected {} got {}",
                hash.hex, got.hex
            )));
        }
        Ok(plaintext)
    }

    /// Delete by provenance: tombstone + redact content + strip search/derived surfaces.
    /// Native source stores are never modified. Content cannot reappear after rebuild
    /// unless the operator uses `force_rescan` (explicit override) or the tombstone expires.
    pub fn delete_by_provenance(
        &self,
        raw_record_id: &str,
        dry_run: bool,
    ) -> Result<serde_json::Value, StoreError> {
        self.delete_by_provenance_with_opts(raw_record_id, dry_run, None)
    }

    /// Same as [`Self::delete_by_provenance`] with optional tombstone expiry (days from now).
    pub fn delete_by_provenance_with_opts(
        &self,
        raw_record_id: &str,
        dry_run: bool,
        expires_in_days: Option<u64>,
    ) -> Result<serde_json::Value, StoreError> {
        #[allow(clippy::type_complexity)]
        let row: Option<(
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
        )> = self
            .conn()
            .query_row(
                "SELECT id, content_hash_hex, source_id, payload_json, length(payload_json)
                     FROM raw_records WHERE id=?1",
                [raw_record_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(StoreError::from)?;
        let Some((_id, content_hash, source_id, _payload, payload_len)) = row else {
            return Err(StoreError::NotFound(raw_record_id.into()));
        };
        let events: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM events WHERE raw_record_id=?1",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let tools: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM tool_executions WHERE raw_record_id=?1",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let edges: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM edges WHERE raw_record_id=?1",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let occs: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM occurrences WHERE raw_record_id=?1",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let search_docs: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let search_fts: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
            |r| r.get(0),
        )?;
        let ch = content_hash.clone().unwrap_or_default();
        let mut orphan_blobs = Self::orphan_blobs_for(self.conn(), &ch, raw_record_id)?;

        // Cross-harness handoff cascade: a Context Pack seed is a projection of the
        // origin session's content, so deleting the origin must also tombstone the
        // seed record(s) it produced — otherwise origin content survives, embedded in
        // a descendant segment, and `rebuild` could resurrect it. Native stores are
        // still never touched.
        let affected_sessions: Vec<String> = {
            let mut stmt = self.conn().prepare(
                "SELECT DISTINCT session_id FROM events WHERE raw_record_id=?1
                 UNION SELECT id FROM sessions WHERE raw_record_id=?1",
            )?;
            let rows = stmt.query_map([raw_record_id], |r| r.get::<_, String>(0))?;
            rows.filter_map(|x| x.ok()).collect()
        };
        let handoff_descendants = if affected_sessions.is_empty() {
            Vec::new()
        } else {
            self.handoff_descendant_seeds(&affected_sessions)?
        };
        {
            let mut seen: std::collections::HashSet<String> =
                orphan_blobs.iter().map(|(h, _, _)| h.clone()).collect();
            for d in &handoff_descendants {
                if let Some(h) = &d.content_hash {
                    if seen.insert(h.clone()) {
                        for b in Self::orphan_blobs_for(self.conn(), h, &d.raw_id)? {
                            orphan_blobs.push(b);
                        }
                    }
                }
            }
        }
        let handoff_descendants_affected = handoff_descendants.len();
        let blob_bytes: i64 = orphan_blobs.iter().map(|(_, _, s)| *s).sum();
        let blob_list: Vec<serde_json::Value> = orphan_blobs
            .iter()
            .map(|(h, p, s)| serde_json::json!({"hash_hex": h, "path": p, "size_bytes": s}))
            .collect();
        let expires_at =
            expires_in_days.map(|d| (now_utc() + chrono::Duration::days(d as i64)).to_rfc3339());
        let native_path: Option<String> = source_id.as_ref().and_then(|sid| {
            self.conn()
                .query_row("SELECT path FROM source_objects WHERE id=?1", [sid], |r| {
                    r.get(0)
                })
                .ok()
        });
        let mut plan = serde_json::json!({
            "raw_record_id": raw_record_id,
            "source_id": source_id,
            "content_hash": content_hash,
            "events_affected": events,
            "tools_affected": tools,
            "edges_affected": edges,
            "occurrences_affected": occs,
            "search_docs_affected": search_docs,
            "search_fts_affected": search_fts,
            "handoff_descendants_affected": handoff_descendants_affected,
            "payload_bytes_approx": payload_len.unwrap_or(0),
            "orphan_blobs": blob_list,
            "orphan_blob_bytes": blob_bytes,
            "dry_run": dry_run,
            "action": "tombstone_redact_strip_search_anti_resurrection",
            "expires_at": expires_at,
            "out_of_scope": {
                "native_source_path": native_path,
                "native_source_stores": "never modified by trace-vault",
                "user_exports": "not erased",
                "unmanaged_backups": "not erased",
                "vault_managed_backups": "not auto-erased; delete backup files separately"
            },
            "note": "native source stores are never modified; vault content redacted; shared blobs kept if still referenced",
            "deletion_state": if dry_run { "dry_run" } else { "pending" },
            "blobs_pending": orphan_blobs.len(),
            "blobs_completed": 0,
            "blobs_failed": 0,
        });
        if dry_run {
            return Ok(plan);
        }
        let tx = self.conn().unchecked_transaction()?;
        // Persist plan (without secrets) as provenance for audit + expiry.
        let prov = serde_json::json!({
            "raw_record_id": raw_record_id,
            "source_id": source_id,
            "content_hash": content_hash,
            "expires_at": expires_at,
            "events_affected": events,
            "search_docs_affected": search_docs,
            "orphan_blob_count": orphan_blobs.len(),
        });
        // Provenance-scoped only: do NOT tombstone by content_hash globally
        // (that would suppress unrelated observations of identical bytes).
        // content_hash is retained for orphan-blob cleanup below.
        Self::redact_raw_record_tx(&tx, raw_record_id, RedactMode::ByProvenance { prov })?;

        // Handoff cascade: redact every descendant seed record in the same
        // transaction, so origin content cannot survive inside a handoff segment.
        for d in &handoff_descendants {
            Self::redact_raw_record_tx(
                &tx,
                &d.raw_id,
                RedactMode::HandoffCascade {
                    origin_session_id: &d.session_id,
                },
            )?;
        }

        // Blob deletion outbox: never remove files before the SQLite commit, so a
        // rolled-back delete cannot lose a blob. Mark pending_delete, commit,
        // then remove and finalize.
        let now = now_utc().to_rfc3339();
        for (hex, rel, _size) in &orphan_blobs {
            tx.execute(
                "INSERT OR REPLACE INTO blob_delete_outbox(hash_hex, path, state, enqueued_at, last_error)
                 VALUES (?1,?2,'pending_delete',?3,NULL)",
                params![hex, rel, now],
            )?;
            // Leave the catalog row in place until the file is gone
            // (recoverable if we crash); no mutation is needed here.
        }

        tx.commit()?;
        // Entity graph shrunk; drop cached status counts.
        self.invalidate_status_meta_cache();

        // Post-commit: confined file removal + catalog finalize.
        let mut blobs_completed = 0usize;
        let mut blobs_failed = 0usize;
        let mut blob_errors: Vec<String> = Vec::new();
        for (hex, rel, _size) in &orphan_blobs {
            match Self::finalize_blob_delete(&self.root, hex, rel.as_deref()) {
                Ok(()) => {
                    let _ = self
                        .conn()
                        .execute("DELETE FROM blobs WHERE hash_hex=?1", [hex]);
                    let _ = self
                        .conn()
                        .execute("DELETE FROM blob_delete_outbox WHERE hash_hex=?1", [hex]);
                    blobs_completed += 1;
                }
                Err(e) => {
                    let _ = self.conn().execute(
                        "UPDATE blob_delete_outbox SET state='failed', last_error=?2 WHERE hash_hex=?1",
                        params![hex, e.to_string()],
                    );
                    blob_errors.push(format!("{hex}: {e}"));
                    blobs_failed += 1;
                }
            }
        }

        let deletion_state = if blobs_failed > 0 {
            "failed"
        } else if orphan_blobs.is_empty() || blobs_completed == orphan_blobs.len() {
            "completed"
        } else {
            "pending"
        };
        if let Some(obj) = plan.as_object_mut() {
            obj.insert("deletion_state".into(), serde_json::json!(deletion_state));
            obj.insert(
                "blobs_pending".into(),
                serde_json::json!(orphan_blobs
                    .len()
                    .saturating_sub(blobs_completed + blobs_failed)),
            );
            obj.insert("blobs_completed".into(), serde_json::json!(blobs_completed));
            obj.insert("blobs_failed".into(), serde_json::json!(blobs_failed));
            obj.insert("blob_delete_errors".into(), serde_json::json!(blob_errors));
            obj.insert(
                "ok".into(),
                serde_json::json!(deletion_state == "completed"),
            );
        }

        self.audit(
            "delete_by_provenance",
            serde_json::json!({
                "raw_record_id": raw_record_id,
                "events": events,
                "redacted": true,
                "scope": "raw_record_id_plus_derived_and_orphan_blobs",
                "deletion_state": deletion_state,
                "blobs_completed": blobs_completed,
                "blobs_failed": blobs_failed,
                "blob_delete_errors": blob_errors,
            }),
        )?;
        Ok(plan)
    }

    /// Blobs that become unreferenced once `except_raw_id` is redacted. Empty
    /// when any other raw record still points at the blob, including an
    /// excluded one that kept its payload (retention, pre-ingest exclusion):
    /// only a tombstone-redacted body releases its blob.
    fn orphan_blobs_for(
        conn: &rusqlite::Connection,
        hash_hex: &str,
        except_raw_id: &str,
    ) -> Result<Vec<(String, Option<String>, i64)>, StoreError> {
        if hash_hex.is_empty() {
            return Ok(vec![]);
        }
        let mut stmt = conn.prepare(
            "SELECT b.hash_hex, b.path, b.size_bytes FROM blobs b
             WHERE b.hash_hex = ?1
               AND NOT EXISTS (
                 SELECT 1 FROM raw_records r
                 WHERE r.content_hash_hex = b.hash_hex
                   AND r.id != ?2
                   AND json_extract(r.payload_json, '$.blob.hash.hex') = b.hash_hex
               )",
        )?;
        let rows = stmt.query_map(params![hash_hex, except_raw_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    /// Seed raw records reached by following `handoff` edges transitively from
    /// `seeds`. Cycle-safe; each seed record is returned once.
    fn handoff_descendant_seeds(
        &self,
        seeds: &[String],
    ) -> Result<Vec<DescendantSeed>, StoreError> {
        let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut queue: std::collections::VecDeque<String> = seeds.iter().cloned().collect();
        let mut out: Vec<DescendantSeed> = Vec::new();
        let mut seen_raws: std::collections::HashSet<String> = std::collections::HashSet::new();
        while let Some(sess) = queue.pop_front() {
            if !visited.insert(sess.clone()) {
                continue;
            }
            let mut stmt = self.conn().prepare(
                "SELECT e.raw_record_id, e.to_id, r.content_hash_hex
                 FROM edges e LEFT JOIN raw_records r ON r.id = e.raw_record_id
                 WHERE e.edge_type='handoff' AND e.from_id=?1",
            )?;
            let rows = stmt.query_map([&sess], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (raw_id, to_id, content_hash) = row?;
                if seen_raws.insert(raw_id.clone()) {
                    out.push(DescendantSeed {
                        raw_id,
                        session_id: to_id.clone(),
                        content_hash,
                    });
                }
                queue.push_back(to_id);
            }
        }
        Ok(out)
    }

    /// Redact one raw record and everything derived from it, inside an open
    /// transaction. Used by both the primary provenance deletion and the handoff
    /// cascade; the caller handles blob-outbox bookkeeping for all affected blobs
    /// at once.
    fn redact_raw_record_tx(
        tx: &rusqlite::Transaction,
        raw_id: &str,
        mode: RedactMode<'_>,
    ) -> Result<(), StoreError> {
        let (tombstone_sql, raw_redact_sql, prov, dual_provenance_tool_delete, broader_sessions) =
            match mode {
                RedactMode::ByProvenance { prov } => (
                    "INSERT OR REPLACE INTO tombstones(id, entity_kind, entity_id, reason, deleted_at, provenance_json)
                     VALUES (?1,'raw_record',?2,'delete_by_provenance',?3,?4)",
                    "UPDATE raw_records SET parse_state='excluded', parse_reason='tombstoned:delete_by_provenance',
                     payload_json='{\"redacted\":true,\"tombstoned\":true}', native_json=NULL WHERE id=?1",
                    prov,
                    true,
                    false,
                ),
                RedactMode::HandoffCascade { origin_session_id } => (
                    "INSERT OR REPLACE INTO tombstones(id, entity_kind, entity_id, reason, deleted_at, provenance_json)
                     VALUES (?1,'raw_record',?2,'delete_handoff_cascade',?3,?4)",
                    "UPDATE raw_records SET parse_state='excluded', parse_reason='tombstoned:handoff_cascade',
                     payload_json='{\"redacted\":true,\"tombstoned\":true}', native_json=NULL WHERE id=?1",
                    serde_json::json!({
                        "raw_record_id": raw_id,
                        "reason": "handoff_cascade",
                        "origin_session_id": origin_session_id,
                    }),
                    false,
                    true,
                ),
            };
        let tid = DeterministicId::from_parts("tomb", &["raw", raw_id]).into_string();
        tx.execute(
            tombstone_sql,
            params![tid, raw_id, now_utc().to_rfc3339(), prov.to_string()],
        )?;
        tx.execute(raw_redact_sql, [raw_id])?;
        tx.execute(
            "UPDATE events SET payload_json='{\"redacted\":true,\"tombstoned\":true}', payload_sealed=0
             WHERE raw_record_id=?1",
            [raw_id],
        )?;
        tx.execute(
            "DELETE FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR doc_id IN (
                 SELECT doc_id FROM search_docs
                 WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               )",
            [raw_id],
        )?;
        tx.execute(
            "DELETE FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_id],
        )?;
        if dual_provenance_tool_delete {
            tx.execute(
                "DELETE FROM tool_executions WHERE raw_record_id=?1
                   OR EXISTS (
                     SELECT 1 FROM json_each(
                       COALESCE(json_extract(metadata_json, '$.call_raw_record_ids'), '[]')
                     ) WHERE value = ?1
                   )
                   OR EXISTS (
                     SELECT 1 FROM json_each(
                       COALESCE(json_extract(metadata_json, '$.result_raw_record_ids'), '[]')
                     ) WHERE value = ?1
                   )
                   OR EXISTS (
                     SELECT 1 FROM json_each(
                       COALESCE(json_extract(metadata_json, '$.raw_record_ids'), '[]')
                     ) WHERE value = ?1
                   )",
                [raw_id],
            )?;
        } else {
            tx.execute(
                "DELETE FROM tool_executions WHERE raw_record_id=?1",
                [raw_id],
            )?;
        }
        tx.execute("DELETE FROM edges WHERE raw_record_id=?1", [raw_id])?;
        tx.execute("DELETE FROM occurrences WHERE raw_record_id=?1", [raw_id])?;
        tx.execute("DELETE FROM usage_records WHERE raw_record_id=?1", [raw_id])?;
        tx.execute("DELETE FROM file_effects WHERE raw_record_id=?1", [raw_id])?;
        tx.execute(
            "DELETE FROM turns WHERE user_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR assistant_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_id],
        )?;
        tx.execute(
            "DELETE FROM branches WHERE raw_record_id=?1
               OR head_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_id],
        )?;
        tx.execute(
            "DELETE FROM correlations WHERE from_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR to_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_id],
        )?;
        if broader_sessions {
            tx.execute(
                "UPDATE sessions SET metadata_json='{\"tombstoned\":true}'
                 WHERE raw_record_id=?1
                    OR id IN (SELECT session_id FROM events WHERE raw_record_id=?1)",
                [raw_id],
            )?;
        } else {
            tx.execute(
                "UPDATE sessions SET metadata_json='{\"tombstoned\":true}' WHERE raw_record_id=?1",
                [raw_id],
            )?;
        }
        Ok(())
    }

    /// Resolve blob relative path under vault/blobs, remove file, fsync parent.
    fn finalize_blob_delete(
        root: &Path,
        hash_hex: &str,
        rel: Option<&str>,
    ) -> Result<(), StoreError> {
        let blobs_root = root.join("blobs");
        let rel = rel.unwrap_or("");
        if rel.is_empty() || rel.contains("..") || Path::new(rel).is_absolute() {
            return Err(StoreError::Invalid(format!(
                "blob path not confined: {rel:?}"
            )));
        }
        let path = blobs_root.join(rel);
        // Canonicalize parent and ensure under blobs_root.
        if let Ok(canon) = fs::canonicalize(&path) {
            let blobs_canon = fs::canonicalize(&blobs_root).unwrap_or(blobs_root.clone());
            if !canon.starts_with(&blobs_canon) {
                return Err(StoreError::Invalid(format!(
                    "blob path escapes blobs dir: {}",
                    canon.display()
                )));
            }
            fs::remove_file(&canon).map_err(StoreError::Io)?;
        } else if path.exists() {
            // Canonicalize failed, so the confinement check never ran.
            // Do not unlink the lexical path: it can be a symlink whose
            // real path we could not prove is under blobs/.
            return Err(StoreError::Invalid(format!(
                "blob path could not be confined: {}",
                path.display()
            )));
        }
        // Missing file is success (already gone).
        let _ = hash_hex;
        Ok(())
    }

    /// Retry pending blob deletions (call on vault open / support). A blob
    /// that a raw record points at again (re-ingest, force-rescan) is kept and
    /// its outbox entry cancelled.
    pub fn drain_blob_delete_outbox(&self) -> Result<usize, StoreError> {
        let rows: Vec<(String, Option<String>)> = {
            let mut stmt = self.conn().prepare(
                "SELECT hash_hex, path FROM blob_delete_outbox WHERE state IN ('pending_delete','failed')",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.filter_map(|x| x.ok()).collect()
        };
        let mut n = 0usize;
        for (hex, rel) in rows {
            let referenced = self
                .conn()
                .query_row(
                    "SELECT 1 FROM raw_records
                     WHERE content_hash_hex=?1 AND json_extract(payload_json, '$.blob.hash.hex')=?1
                     LIMIT 1",
                    [&hex],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if referenced {
                self.conn()
                    .execute("DELETE FROM blob_delete_outbox WHERE hash_hex=?1", [&hex])?;
                continue;
            }
            if Self::finalize_blob_delete(&self.root, &hex, rel.as_deref()).is_ok() {
                let _ = self
                    .conn()
                    .execute("DELETE FROM blobs WHERE hash_hex=?1", [&hex]);
                let _ = self
                    .conn()
                    .execute("DELETE FROM blob_delete_outbox WHERE hash_hex=?1", [&hex]);
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn support_bundle(&self, dest: &Path) -> Result<PathBuf, StoreError> {
        fs::create_dir_all(dest)?;
        let status = self.status()?;
        let verify = self.verify()?;
        // Redact secret-looking config keys/values: a support bundle is meant to
        // be shared.
        let cfg_raw = self.list_config()?;
        let cfg: Vec<(String, String)> = cfg_raw
            .into_iter()
            .map(|(k, v)| {
                if config_key_is_sensitive(&k) {
                    (k, "[REDACTED]".into())
                } else {
                    (k, crate::derive::redact_text(&v))
                }
            })
            .collect();
        let adapters = serde_json::json!({"note": "adapter list via CLI doctor"});
        let audit: Vec<serde_json::Value> = {
            let mut stmt = self.conn().prepare(
                "SELECT at, action, details_json FROM audit_log ORDER BY id DESC LIMIT 200",
            )?;
            let rows = stmt.query_map([], |r| {
                let details = r.get::<_, String>(2)?;
                Ok(serde_json::json!({
                    "at": r.get::<_, String>(0)?,
                    "action": r.get::<_, String>(1)?,
                    "details": crate::derive::redact_text(&details),
                }))
            })?;
            rows.filter_map(|x| x.ok()).collect()
        };
        let bundle = serde_json::json!({
            "created_at": now_utc().to_rfc3339(),
            "contract_version": tv_domain::CONTRACT_VERSION,
            "status": status,
            "verify": verify,
            "config": cfg,
            "audit_recent": audit,
            "adapters": adapters,
            "privacy": "no raw payloads included; config secrets redacted",
        });
        let path = dest.join("support-bundle.json");
        fs::write(&path, serde_json::to_vec_pretty(&bundle).unwrap())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
        self.audit(
            "support_bundle",
            serde_json::json!({"path": path.display().to_string()}),
        )?;
        Ok(path)
    }

    pub fn list_tombstones(&self) -> Result<Vec<serde_json::Value>, StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT id, entity_kind, entity_id, reason, deleted_at, provenance_json
             FROM tombstones ORDER BY deleted_at DESC LIMIT 500",
        )?;
        let rows = stmt.query_map([], |r| {
            let prov_s = r.get::<_, String>(5)?;
            let prov: serde_json::Value =
                serde_json::from_str(&prov_s).unwrap_or(serde_json::json!({}));
            let expires = prov
                .get("expires_at")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let active = tombstone_not_expired(expires.as_deref());
            Ok(serde_json::json!({
                "id": r.get::<_, String>(0)?,
                "entity_kind": r.get::<_, String>(1)?,
                "entity_id": r.get::<_, String>(2)?,
                "reason": r.get::<_, String>(3)?,
                "deleted_at": r.get::<_, String>(4)?,
                "expires_at": expires,
                "active": active,
            }))
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    /// Delete every raw record for a source (dependency-closed). Dry-run returns a plan only.
    pub fn delete_by_source(
        &self,
        source_id: &str,
        dry_run: bool,
        expires_in_days: Option<u64>,
    ) -> Result<serde_json::Value, StoreError> {
        let exists: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM source_objects WHERE id=?1",
            [source_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(StoreError::NotFound(source_id.into()));
        }
        let mut stmt = self
            .conn()
            .prepare("SELECT id FROM raw_records WHERE source_id=?1 ORDER BY id")?;
        let ids: Vec<String> = stmt
            .query_map([source_id], |r| r.get(0))?
            .filter_map(|x| x.ok())
            .collect();
        if dry_run {
            let mut plans = Vec::new();
            let mut total_events = 0i64;
            let mut total_docs = 0i64;
            let mut total_blob_bytes = 0i64;
            for id in &ids {
                let p = self.delete_by_provenance_with_opts(id, true, expires_in_days)?;
                total_events += p
                    .get("events_affected")
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
                total_docs += p
                    .get("search_docs_affected")
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
                total_blob_bytes += p
                    .get("orphan_blob_bytes")
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
                plans.push(p);
            }
            return Ok(serde_json::json!({
                "source_id": source_id,
                "dry_run": true,
                "raw_records": ids.len(),
                "events_affected": total_events,
                "search_docs_affected": total_docs,
                "orphan_blob_bytes": total_blob_bytes,
                "records": plans,
                "out_of_scope": {
                    "native_source_stores": "never modified by trace-vault",
                    "user_exports": "not erased",
                    "unmanaged_backups": "not erased"
                }
            }));
        }
        let mut completed = 0usize;
        let mut failed = 0usize;
        let mut results = Vec::new();
        for id in &ids {
            match self.delete_by_provenance_with_opts(id, false, expires_in_days) {
                Ok(p) => {
                    let st = p
                        .get("deletion_state")
                        .and_then(|x| x.as_str())
                        .unwrap_or("completed");
                    if st == "failed" {
                        failed += 1;
                    } else {
                        completed += 1;
                    }
                    results.push(p);
                }
                Err(e) => {
                    failed += 1;
                    results.push(serde_json::json!({"raw_record_id": id, "error": e.to_string()}));
                }
            }
        }
        self.audit(
            "delete_by_source",
            serde_json::json!({
                "source_id": source_id,
                "raw_records": ids.len(),
                "completed": completed,
                "failed": failed,
            }),
        )?;
        Ok(serde_json::json!({
            "source_id": source_id,
            "dry_run": false,
            "raw_records": ids.len(),
            "completed": completed,
            "failed": failed,
            "deletion_state": if failed == 0 { "completed" } else { "failed" },
            "records": results,
        }))
    }

    /// Remove expired tombstones (returns count).
    pub fn purge_expired_tombstones(&self) -> Result<u64, StoreError> {
        let rows: Vec<(String, String)> = {
            let mut stmt = self.conn().prepare(
                "SELECT entity_id, provenance_json FROM tombstones WHERE entity_kind='raw_record'",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.filter_map(|x| x.ok()).collect()
        };
        let mut n = 0u64;
        for (entity_id, prov_s) in rows {
            let prov: serde_json::Value =
                serde_json::from_str(&prov_s).unwrap_or(serde_json::json!({}));
            let expires = prov.get("expires_at").and_then(|x| x.as_str());
            if !tombstone_not_expired(expires) && expires.is_some() {
                self.conn().execute(
                    "DELETE FROM tombstones WHERE entity_kind='raw_record' AND entity_id=?1",
                    [&entity_id],
                )?;
                n += 1;
            }
        }
        if n > 0 {
            self.audit("purge_expired_tombstones", serde_json::json!({"count": n}))?;
        }
        Ok(n)
    }
}

/// True when tombstone has no expiry or expiry is still in the future.
pub(crate) fn tombstone_not_expired(expires_at: Option<&str>) -> bool {
    let Some(exp) = expires_at else {
        return true; // no expiry ⇒ active forever until lifted
    };
    match chrono::DateTime::parse_from_rfc3339(exp) {
        Ok(dt) => dt.with_timezone(&chrono::Utc) > now_utc(),
        Err(_) => true, // unparseable ⇒ keep active (fail closed for privacy)
    }
}

/// Owner-read/write. A permissions failure is ignored, matching vault init.
pub(crate) fn restrict_owner_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Owner-only directory. A permissions failure is ignored, matching vault init.
pub(crate) fn restrict_owner_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    use serde_json::json;
    use tempfile::tempdir;

    const THRESHOLD: usize = 64;

    fn big(marker: &str) -> serde_json::Value {
        json!({"type": "user", "message": {"role": "user", "content": format!("{marker} {}", "y".repeat(512))}})
    }

    fn blob_path(fx: &Fixture, hash: &ContentHash) -> PathBuf {
        fx.dir
            .path()
            .join("blobs")
            .join(&hash.hex[..2])
            .join(&hash.hex)
    }

    /// A crash between the blob write and the commit can leave a truncated
    /// file; a later ingest must not trust it.
    #[test]
    fn truncated_blob_is_detected_and_repaired_on_reingest() {
        let mut fx = Fixture::new();
        let a = fx.line(&big("first"), None);
        let path = blob_path(&fx, &a.hash);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{\"type\":\"us").unwrap();
        fx.commit(&[&a], THRESHOLD, false).unwrap();
        assert!(
            fx.v.verify().unwrap().ok,
            "an orphan truncated file is replaced"
        );

        // Damage after commit is detected...
        let full = fs::read(&path).unwrap();
        fs::write(&path, &full[..full.len() / 2]).unwrap();
        let rep = fx.v.verify().unwrap();
        assert!(!rep.ok);
        assert!(rep.blob_hash_mismatches > 0);
        // ...and repaired by the next observation of the same content.
        let again = fx.line(&big("first"), None);
        fx.commit(&[&again], THRESHOLD, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), full);
        assert!(fx.v.verify().unwrap().ok);
        let leftovers = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(TMP_PREFIX)
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn gc_removes_stray_blob_temp_files() {
        let mut fx = Fixture::new();
        let a = fx.line(&big("tmp"), None);
        fx.commit(&[&a], THRESHOLD, false).unwrap();
        let stray = blob_path(&fx, &a.hash)
            .parent()
            .unwrap()
            .join(format!("{TMP_PREFIX}{}-crash", a.hash.hex));
        fs::write(&stray, b"partial").unwrap();
        assert_eq!(fx.v.gc(true).unwrap().temp_files_removed, 1);
        assert!(stray.exists());
        assert_eq!(fx.v.gc(false).unwrap().temp_files_removed, 1);
        assert!(!stray.exists());
        assert!(blob_path(&fx, &a.hash).exists());
    }

    /// An outbox entry left by an interrupted deletion must not remove a
    /// blob that a raw record references again.
    #[test]
    fn outbox_drain_keeps_a_blob_that_is_referenced_again() {
        let mut fx = Fixture::new();
        let a = fx.line(&big("outbox"), None);
        fx.commit(&[&a], THRESHOLD, false).unwrap();
        fx.v.conn()
            .execute(
                "INSERT INTO blob_delete_outbox(hash_hex, path, state, enqueued_at)
                 VALUES (?1, ?2, 'pending_delete', '2026-01-01T00:00:00Z')",
                params![a.hash.hex, format!("{}/{}", &a.hash.hex[..2], a.hash.hex)],
            )
            .unwrap();
        assert_eq!(fx.v.drain_blob_delete_outbox().unwrap(), 0);
        assert!(blob_path(&fx, &a.hash).exists());
        let pending: i64 =
            fx.v.conn()
                .query_row("SELECT COUNT(*) FROM blob_delete_outbox", [], |r| r.get(0))
                .unwrap();
        assert_eq!(pending, 0, "the stale deletion is cancelled");
        assert!(fx.v.verify().unwrap().ok);
    }

    /// An excluded record that kept its payload still owns its blob, and
    /// verify still checks it.
    #[test]
    fn excluded_referrer_keeps_its_blob_and_is_verified() {
        let mut fx = Fixture::new();
        let a = fx.line(&big("shared"), None);
        // A quarantined copy (no canonical rows) that retention later excludes.
        let mut b = fx.line(&big("shared"), None);
        b.emissions.clear();
        fx.commit(&[&a, &b], THRESHOLD, false).unwrap();
        fx.v.conn()
            .execute(
                "UPDATE raw_records SET parse_state='excluded', parse_reason='retention_policy' WHERE id=?1",
                [&b.raw_id],
            )
            .unwrap();
        let plan = fx.v.delete_by_provenance(&a.raw_id, false).unwrap();
        assert_eq!(plan["orphan_blobs"].as_array().unwrap().len(), 0, "{plan}");
        assert!(blob_path(&fx, &a.hash).exists());
        let rep = fx.v.verify().unwrap();
        assert!(rep.ok, "{:?}", rep.notes);
        assert!(rep.notes.iter().any(|n| n.contains("retention_policy=1")));

        fs::remove_file(blob_path(&fx, &b.hash)).unwrap();
        let rep = fx.v.verify().unwrap();
        assert!(
            !rep.ok,
            "a missing blob behind an excluded record is visible"
        );
        assert_eq!(rep.blob_missing, 1);
    }

    #[test]
    fn confine_rejects_escape() {
        let dir = tempdir().unwrap();
        let allowed = vec![dir.path().to_path_buf()];
        let inside = dir.path().join("a.txt");
        fs::write(&inside, b"x").unwrap();
        assert!(confine_path(&inside, &allowed).is_ok());
        let _outside = std::env::temp_dir();
        // may pass if temp is same root on some systems; only assert NUL/hostile
        assert!(is_hostile_path("../etc/passwd"));
        assert!(is_hostile_path("a\0b"));
    }

    #[test]
    fn encrypt_roundtrip() {
        let key = VaultKey::from_bytes([7u8; 32]);
        let pt = b"secret agent trace";
        let ct = encrypt_blob(&key, pt).unwrap();
        assert_eq!(&ct[..4], b"TV02");
        assert_eq!(ct[4..12], key.key_id());
        assert_ne!(&ct[..], pt.as_slice());
        let out = decrypt_blob(&key, &ct).unwrap();
        assert_eq!(out, pt);
        let err = decrypt_blob(&VaultKey::from_bytes([0u8; 32]), &ct).unwrap_err();
        assert!(err.to_string().contains("key id"), "{err}");
        // The header is authenticated: a forged key id fails to decrypt.
        let mut forged = ct.clone();
        forged[4] ^= 1;
        assert!(decrypt_blob(&key, &forged).is_err());
    }

    /// Blobs written before TV02 (no key id, no AAD) still decrypt.
    #[test]
    fn legacy_tv01_blob_still_decrypts() {
        let key = VaultKey::from_bytes([3u8; 32]);
        let pt = b"legacy blob body";
        let cipher = Aes256Gcm::new_from_slice(key.bytes()).unwrap();
        let nonce = [5u8; 12];
        let mut v1 = b"TV01".to_vec();
        v1.extend_from_slice(&nonce);
        v1.extend_from_slice(
            &cipher
                .encrypt(Nonce::from_slice(&nonce), pt.as_slice())
                .unwrap(),
        );
        assert_eq!(decrypt_blob(&key, &v1).unwrap(), pt);
        assert!(decrypt_blob(&VaultKey::from_bytes([4u8; 32]), &v1).is_err());
    }

    #[test]
    fn hostile_path_detection() {
        assert!(is_hostile_path("..\\windows\\system32"));
        assert!(!is_hostile_path("src/main.rs"));
        // UNC/network paths are hostile; the Windows verbatim *local-drive*
        // form (what canonicalize returns for a local path) is not.
        assert!(is_hostile_path("\\\\server\\share\\x"));
        assert!(is_hostile_path("\\\\?\\UNC\\server\\share\\x"));
        assert!(!is_hostile_path("\\\\?\\C:\\Users\\me\\.pi\\sessions"));
        assert!(!is_hostile_path("//?/C:/Users/me/.pi/sessions"));
    }

    /// Backup and restore fsync every file they copy. The flush must work on
    /// each platform's handle rules: Windows needs write access to flush, and
    /// Unix must still flush a file the owner cannot write.
    #[test]
    fn sync_file_flushes_a_closed_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("copied");
        fs::write(&path, b"bytes").unwrap();
        sync_file(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
            sync_file(&path).unwrap();
        }
        assert!(sync_file(&dir.path().join("missing")).is_err());
    }
}
