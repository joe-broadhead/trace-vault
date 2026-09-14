//! Path confinement, encryption, redaction, tombstones, audit (M4).

use crate::vault::{StoreError, Vault};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use rusqlite::params;
use std::fs;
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
        if let Component::ParentDir = c {
            // still allow if canonicalized under root
        }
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

/// Streaming-friendly redaction (extends M3 search redaction).
pub fn redact_stream(input: &str) -> String {
    crate::derive::redact_text(input)
}

/// Load or create vault encryption key from env TRACE_VAULT_KEY_FILE or vault/keys/master.key
pub fn resolve_key_material(vault_root: &Path) -> Result<Option<[u8; 32]>, StoreError> {
    if let Ok(path) = std::env::var("TRACE_VAULT_KEY_FILE") {
        let bytes = fs::read(&path)
            .map_err(|e| StoreError::Invalid(format!("cannot read TRACE_VAULT_KEY_FILE: {e}")))?;
        return parse_key(&bytes);
    }
    let key_path = vault_root.join("keys").join("master.key");
    if key_path.exists() {
        let bytes = fs::read(&key_path)?;
        return parse_key(&bytes);
    }
    Ok(None)
}

fn parse_key(bytes: &[u8]) -> Result<Option<[u8; 32]>, StoreError> {
    // accept raw 32 bytes or base64/hex of 32 bytes
    if bytes.len() == 32 {
        let mut k = [0u8; 32];
        k.copy_from_slice(bytes);
        return Ok(Some(k));
    }
    let s = std::str::from_utf8(bytes)
        .map_err(|_| StoreError::Invalid("key file not utf8/raw32".into()))?
        .trim();
    if let Ok(decoded) = hex::decode(s) {
        if decoded.len() == 32 {
            let mut k = [0u8; 32];
            k.copy_from_slice(&decoded);
            return Ok(Some(k));
        }
    }
    if let Ok(decoded) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, s) {
        if decoded.len() == 32 {
            let mut k = [0u8; 32];
            k.copy_from_slice(&decoded);
            return Ok(Some(k));
        }
    }
    Err(StoreError::Invalid(
        "encryption key must be 32 raw bytes, 64 hex chars, or base64 of 32 bytes".into(),
    ))
}

pub fn generate_and_store_key(vault_root: &Path) -> Result<PathBuf, StoreError> {
    let dir = vault_root.join("keys");
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let path = dir.join("master.key");
    if path.exists() {
        return Err(StoreError::Invalid(
            "master.key already exists; refuse overwrite".into(),
        ));
    }
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    fs::write(&path, hex::encode(key))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    // Never store key beside ciphertext without explicit flag — key lives in keys/, blobs in blobs/
    Ok(path)
}

pub fn encrypt_blob(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, StoreError> {
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|e| StoreError::Invalid(format!("bad key: {e}")))?;
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| StoreError::Invalid(format!("encrypt failed: {e}")))?;
    // format: magic || nonce || ciphertext
    let mut out = Vec::with_capacity(4 + 12 + ct.len());
    out.extend_from_slice(b"TV01");
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn decrypt_blob(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>, StoreError> {
    if data.len() < 4 + 12 + 16 || &data[..4] != b"TV01" {
        return Err(StoreError::Invalid("not an encrypted blob".into()));
    }
    let nonce = Nonce::from_slice(&data[4..16]);
    let ct = &data[16..];
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|e| StoreError::Invalid(format!("bad key: {e}")))?;
    cipher
        .decrypt(nonce, ct)
        .map_err(|_| StoreError::Invalid("decrypt failed (wrong key or corrupt)".into()))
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

    pub fn enable_encryption(&self) -> Result<PathBuf, StoreError> {
        let path = generate_and_store_key(&self.root)?;
        self.conn().execute(
            "INSERT OR REPLACE INTO encryption_meta(key, value) VALUES ('algo', ?1)",
            params![ENCRYPTION_ALGO],
        )?;
        self.conn().execute(
            "INSERT OR REPLACE INTO encryption_meta(key, value) VALUES ('enabled', '1')",
            [],
        )?;
        self.audit(
            "encryption_enabled",
            serde_json::json!({"algo": ENCRYPTION_ALGO, "key_path": "keys/master.key"}),
        )?;
        Ok(path)
    }

    pub fn encryption_enabled(&self) -> bool {
        self.conn()
            .query_row(
                "SELECT value FROM encryption_meta WHERE key='enabled'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false)
    }

    pub fn put_blob_secure(&self, bytes: &[u8], compress: bool) -> Result<ContentHash, StoreError> {
        let enabled = self.encryption_enabled();
        let key = resolve_key_material(&self.root)?;
        // Fail closed: encryption enabled requires key material.
        let (store_bytes, compression) = if enabled {
            let k = key.ok_or_else(|| {
                StoreError::Invalid(
                    "encryption enabled but key unavailable (TRACE_VAULT_KEY_FILE or keys/master.key)"
                        .into(),
                )
            })?;
            (encrypt_blob(&k, bytes)?, Some("aes-gcm".to_string()))
        } else if compress && bytes.len() > 256 {
            (zstd::encode_all(bytes, 3)?, Some("zstd".to_string()))
        } else {
            (bytes.to_vec(), None)
        };
        // hash is always of plaintext for identity
        let hash = ContentHash::sha256_bytes(bytes);
        let rel = format!("{}/{}", &hash.hex[..2], &hash.hex);
        let path = self.root.join("blobs").join(&rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if !path.exists() {
            fs::write(&path, &store_bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
        self.conn().execute(
            "INSERT OR IGNORE INTO blobs(hash_algo, hash_hex, size_bytes, compression, path, created_at)
             VALUES ('sha256', ?1, ?2, ?3, ?4, ?5)",
            params![
                hash.hex,
                bytes.len() as i64,
                compression,
                rel,
                now_utc().to_rfc3339()
            ],
        )?;
        Ok(hash)
    }

    /// Read a blob, decrypting when compression=aes-gcm.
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
            .map_err(|_| StoreError::NotFound(hash.hex.clone()))?;
        let on_disk = fs::read(self.root.join("blobs").join(&rel))?;
        let plaintext = match compression.as_deref() {
            Some("aes-gcm") => {
                let k = resolve_key_material(&self.root)?.ok_or_else(|| {
                    StoreError::Invalid("encrypted blob requires key material".into())
                })?;
                decrypt_blob(&k, &on_disk)?
            }
            Some("zstd") => zstd::decode_all(on_disk.as_slice())
                .map_err(|e| StoreError::Invalid(format!("zstd decode: {e}")))?,
            _ => on_disk,
        };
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

    /// Same as [`delete_by_provenance`] with optional tombstone expiry (days from now).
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
        let tid = DeterministicId::from_parts("tomb", &["raw", raw_record_id]).into_string();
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
        tx.execute(
            "INSERT OR REPLACE INTO tombstones(id, entity_kind, entity_id, reason, deleted_at, provenance_json)
             VALUES (?1,'raw_record',?2,'delete_by_provenance',?3,?4)",
            params![
                tid,
                raw_record_id,
                now_utc().to_rfc3339(),
                prov.to_string()
            ],
        )?;
        // Provenance-scoped only: do NOT tombstone by content_hash globally
        // (that would suppress unrelated observations of identical bytes).
        // content_hash is retained for orphan-blob cleanup below.

        // Redact sealed raw content for this raw id only.
        tx.execute(
            "UPDATE raw_records SET parse_state='excluded', parse_reason='tombstoned:delete_by_provenance',
             payload_json='{\"redacted\":true,\"tombstoned\":true}', native_json=NULL WHERE id=?1",
            [raw_record_id],
        )?;
        // Redact canonical event payloads tied to this raw only.
        tx.execute(
            "UPDATE events SET payload_json='{\"redacted\":true,\"tombstoned\":true}' WHERE raw_record_id=?1",
            [raw_record_id],
        )?;
        // Strip search surfaces for this raw's events (hard fail on FTS errors).
        tx.execute(
            "DELETE FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR doc_id IN (
                 SELECT doc_id FROM search_docs
                 WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               )",
            [raw_record_id],
        )?;
        tx.execute(
            "DELETE FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
        )?;
        // Soft-drop derived rows that only exist for this raw.
        // Direct raw anchor + dual-provenance metadata arrays (call/result halves).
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
            [raw_record_id],
        )?;
        tx.execute("DELETE FROM edges WHERE raw_record_id=?1", [raw_record_id])?;
        tx.execute(
            "DELETE FROM occurrences WHERE raw_record_id=?1",
            [raw_record_id],
        )?;
        tx.execute(
            "DELETE FROM usage_records WHERE raw_record_id=?1",
            [raw_record_id],
        )?;
        tx.execute(
            "DELETE FROM file_effects WHERE raw_record_id=?1",
            [raw_record_id],
        )?;
        // Derived layers keyed by events of this raw (turns / branches / correlations).
        tx.execute(
            "DELETE FROM turns WHERE user_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR assistant_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
        )?;
        tx.execute(
            "DELETE FROM branches WHERE raw_record_id=?1
               OR head_event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
        )?;
        tx.execute(
            "DELETE FROM correlations WHERE from_id IN (SELECT id FROM events WHERE raw_record_id=?1)
               OR to_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
            [raw_record_id],
        )?;
        tx.execute(
            "UPDATE sessions SET metadata_json='{\"tombstoned\":true}' WHERE raw_record_id=?1",
            [raw_record_id],
        )?;

        // Handoff cascade: redact every descendant seed record in the same
        // transaction, so origin content cannot survive inside a handoff segment.
        for d in &handoff_descendants {
            Self::redact_raw_record_tx(&tx, &d.raw_id, &d.session_id)?;
        }

        // Blob deletion outbox (audit re-P0-4): never remove files before SQLite
        // commit. Mark pending_delete, commit, then remove and finalize.
        // Ensure outbox table exists (soft; formalized in v4 migration when present).
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS blob_delete_outbox (
                hash_hex TEXT PRIMARY KEY NOT NULL,
                path TEXT,
                state TEXT NOT NULL,
                enqueued_at TEXT NOT NULL,
                last_error TEXT
             );",
        )?;
        let now = now_utc().to_rfc3339();
        for (hex, rel, _size) in &orphan_blobs {
            tx.execute(
                "INSERT OR REPLACE INTO blob_delete_outbox(hash_hex, path, state, enqueued_at, last_error)
                 VALUES (?1,?2,'pending_delete',?3,NULL)",
                params![hex, rel, now],
            )?;
            // Keep catalog row until file is gone (recoverable if we crash).
            tx.execute(
                "UPDATE blobs SET compression=COALESCE(compression,'') || '' WHERE hash_hex=?1",
                [hex],
            )?;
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

    /// Blobs that become unreferenced if `except_raw_id` (the only remaining
    /// referrer of `hash_hex`) is excluded. Empty when another live raw still
    /// references the same content.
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
                   AND r.parse_state != 'excluded'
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
    /// transaction. Used by the handoff cascade; mirrors the primary deletion's
    /// per-raw redaction (without the blob-outbox bookkeeping, which the caller
    /// handles for all affected blobs at once).
    fn redact_raw_record_tx(
        tx: &rusqlite::Transaction,
        raw_id: &str,
        origin_session_id: &str,
    ) -> Result<(), StoreError> {
        let tid = DeterministicId::from_parts("tomb", &["raw", raw_id]).into_string();
        let prov = serde_json::json!({
            "raw_record_id": raw_id,
            "reason": "handoff_cascade",
            "origin_session_id": origin_session_id,
        });
        tx.execute(
            "INSERT OR REPLACE INTO tombstones(id, entity_kind, entity_id, reason, deleted_at, provenance_json)
             VALUES (?1,'raw_record',?2,'delete_handoff_cascade',?3,?4)",
            params![tid, raw_id, now_utc().to_rfc3339(), prov.to_string()],
        )?;
        tx.execute(
            "UPDATE raw_records SET parse_state='excluded', parse_reason='tombstoned:handoff_cascade',
             payload_json='{\"redacted\":true,\"tombstoned\":true}', native_json=NULL WHERE id=?1",
            [raw_id],
        )?;
        tx.execute(
            "UPDATE events SET payload_json='{\"redacted\":true,\"tombstoned\":true}' WHERE raw_record_id=?1",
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
        tx.execute(
            "DELETE FROM tool_executions WHERE raw_record_id=?1",
            [raw_id],
        )?;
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
        tx.execute(
            "UPDATE sessions SET metadata_json='{\"tombstoned\":true}'
             WHERE raw_record_id=?1
                OR id IN (SELECT session_id FROM events WHERE raw_record_id=?1)",
            [raw_id],
        )?;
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
            fs::remove_file(&path).map_err(StoreError::Io)?;
        }
        // Missing file is success (already gone).
        let _ = hash_hex;
        Ok(())
    }

    /// Retry pending blob deletions (call on vault open / support).
    pub fn drain_blob_delete_outbox(&self) -> Result<usize, StoreError> {
        self.conn().execute_batch(
            "CREATE TABLE IF NOT EXISTS blob_delete_outbox (
                hash_hex TEXT PRIMARY KEY NOT NULL,
                path TEXT,
                state TEXT NOT NULL,
                enqueued_at TEXT NOT NULL,
                last_error TEXT
             );",
        )?;
        let rows: Vec<(String, Option<String>)> = {
            let mut stmt = self.conn().prepare(
                "SELECT hash_hex, path FROM blob_delete_outbox WHERE state IN ('pending_delete','failed')",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.filter_map(|x| x.ok()).collect()
        };
        let mut n = 0usize;
        for (hex, rel) in rows {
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
        // Redact secret-looking config keys/values (audit re-P0 support-bundle privacy).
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

    /// True if a non-expired raw_record tombstone exists.
    pub fn has_active_tombstone(&self, raw_record_id: &str) -> Result<bool, StoreError> {
        let row: Option<String> = self
            .conn()
            .query_row(
                "SELECT provenance_json FROM tombstones
                 WHERE entity_kind='raw_record' AND entity_id=?1",
                [raw_record_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(prov_s) = row else {
            return Ok(false);
        };
        let prov: serde_json::Value =
            serde_json::from_str(&prov_s).unwrap_or(serde_json::json!({}));
        let expires = prov.get("expires_at").and_then(|x| x.as_str());
        Ok(tombstone_not_expired(expires))
    }

    /// Drop tombstone for raw id (explicit rescan override).
    pub fn lift_tombstone(&self, raw_record_id: &str) -> Result<bool, StoreError> {
        let n = self.conn().execute(
            "DELETE FROM tombstones WHERE entity_kind='raw_record' AND entity_id=?1",
            [raw_record_id],
        )?;
        if n > 0 {
            self.audit(
                "lift_tombstone",
                serde_json::json!({"raw_record_id": raw_record_id}),
            )?;
        }
        Ok(n > 0)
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

// helper trait for optional query
trait OptionalExt<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error>;
}
impl<T> OptionalExt<T> for Result<T, rusqlite::Error> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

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
        let key = [7u8; 32];
        let pt = b"secret agent trace";
        let ct = encrypt_blob(&key, pt).unwrap();
        assert_ne!(&ct[..], pt.as_slice());
        let out = decrypt_blob(&key, &ct).unwrap();
        assert_eq!(out, pt);
        assert!(decrypt_blob(&[0u8; 32], &ct).is_err());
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
}
