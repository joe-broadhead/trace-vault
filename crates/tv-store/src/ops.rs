//! Backup, restore, GC, retention operators.

use crate::vault::Vault;
use std::fs;
use std::path::{Path, PathBuf};
use tv_domain::time::now_utc;
use uuid::Uuid;

/// Restores a process-global env var to its prior value on drop.
struct EnvVarGuard {
    key: &'static str,
    prev: Option<String>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let prev = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

#[derive(Debug, serde::Serialize)]
pub struct BackupReport {
    pub backup_id: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub created_at: String,
}

#[derive(Debug, serde::Serialize)]
pub struct GcReport {
    pub blobs_removed: u64,
    /// Leftover temp files from blob writes interrupted by a crash.
    pub temp_files_removed: u64,
    pub dry_run: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct RetentionReport {
    /// Quarantined raw records marked `excluded`. Their payload bytes are kept
    /// (and still verified); nothing is tombstoned or deleted.
    pub raw_excluded: u64,
    pub dry_run: bool,
    pub older_than_days: u64,
    /// Layer targeted by this retention action.
    pub layer: String,
    /// Operator note: what is not deleted.
    pub out_of_scope: Vec<String>,
}

impl Vault {
    pub fn backup_to(&self, dest_dir: &Path) -> Result<BackupReport, crate::vault::StoreError> {
        fs::create_dir_all(dest_dir)?;
        let id = Uuid::new_v4().to_string();
        let dest = dest_dir.join(format!("vault-backup-{id}.sqlite3"));
        // Online backup from open connection
        {
            let mut dst = rusqlite::Connection::open(&dest)?;
            let src = self.conn();
            let backup = rusqlite::backup::Backup::new(src, &mut dst)?;
            backup.run_to_completion(100, std::time::Duration::from_millis(1), None)?;
        }
        crate::security::restrict_owner_file(&dest);
        // copy blobs dir if present
        let blobs_src = self.root.join("blobs");
        if blobs_src.exists() {
            copy_dir(&blobs_src, &dest_dir.join(format!("blobs-{id}")))?;
        }
        let meta = fs::metadata(&dest)?;
        // Key-aware checksummed backup manifest (audit re-P0-15).
        let bytes = fs::read(&dest)?;
        let sha = tv_domain::hash::ContentHash::sha256_bytes(&bytes);
        let enc = self.encryption_enabled();
        // Inventory blob files (path + sha256) for restore qualification (audit re-P1-2).
        let mut blob_files = Vec::new();
        let blobs_copy = dest_dir.join(format!("blobs-{id}"));
        if blobs_copy.is_dir() {
            fn walk(dir: &Path, root: &Path, out: &mut Vec<serde_json::Value>) {
                if let Ok(rd) = fs::read_dir(dir) {
                    for ent in rd.flatten() {
                        let p = ent.path();
                        if p.is_dir() {
                            walk(&p, root, out);
                        } else if p.is_file() {
                            if let Ok(b) = fs::read(&p) {
                                let rel = p.strip_prefix(root).unwrap_or(&p);
                                let h = tv_domain::hash::ContentHash::sha256_bytes(&b);
                                out.push(serde_json::json!({
                                    "path": rel.display().to_string(),
                                    "sha256": h.hex,
                                    "bytes": b.len(),
                                }));
                            }
                        }
                    }
                }
            }
            walk(&blobs_copy, &blobs_copy, &mut blob_files);
        }
        let key_fp = {
            let kp = self.root.join("keys").join("master.key");
            if kp.exists() {
                fs::read(&kp)
                    .ok()
                    .map(|b| tv_domain::hash::ContentHash::sha256_bytes(&b).hex)
            } else {
                None
            }
        };
        let manifest = serde_json::json!({
            "kind": "vault_backup_manifest",
            "schema": 2,
            "backup_id": id,
            "created_at": now_utc().to_rfc3339(),
            "sqlite_sha256": sha.hex,
            "sqlite_bytes": meta.len(),
            "encryption_enabled": enc,
            "encryption_key_sha256": key_fp,
            "blob_files": blob_files,
            "blob_file_count": blob_files.len(),
            "schema_user_version": tv_domain::SCHEMA_USER_VERSION,
            "contract_version": tv_domain::CONTRACT_VERSION,
        });
        let man_path = dest_dir.join(format!("vault-backup-{id}.manifest.json"));
        fs::write(&man_path, serde_json::to_string_pretty(&manifest).unwrap())?;
        crate::security::restrict_owner_file(&man_path);
        Ok(BackupReport {
            backup_id: id,
            path: dest,
            bytes: meta.len(),
            created_at: now_utc().to_rfc3339(),
        })
    }

    /// Restore into `dest_root` via a staging directory, verify, then atomically adopt.
    /// On verification failure the staging tree is discarded and `dest_root` is left untouched
    /// (or removed if we created it empty for adoption).
    ///
    /// `canonical_reproject` runs after structural verify + derived rebuild (audit re-P0-3).
    /// Pass `|_| Ok(())` for unit tests; production CLI supplies adapter reproject compare.
    pub fn restore_from(
        &self,
        backup_sqlite: &Path,
        dest_root: &Path,
    ) -> Result<PathBuf, crate::vault::StoreError> {
        self.restore_from_with_reproject(backup_sqlite, dest_root, |_| Ok(()))
    }

    pub fn restore_from_with_reproject<F>(
        &self,
        backup_sqlite: &Path,
        dest_root: &Path,
        mut canonical_reproject: F,
    ) -> Result<PathBuf, crate::vault::StoreError>
    where
        F: FnMut(&Vault) -> Result<(), crate::vault::StoreError>,
    {
        if !backup_sqlite.exists() {
            return Err(crate::vault::StoreError::NotFound(
                backup_sqlite.display().to_string(),
            ));
        }
        let parent = dest_root
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;
        let staging = parent.join(format!(".tv-restore-staging-{}", Uuid::new_v4()));
        if staging.exists() {
            let _ = fs::remove_dir_all(&staging);
        }
        fs::create_dir_all(&staging)?;

        let dest_db = staging.join("vault.sqlite3");
        fs::copy(backup_sqlite, &dest_db)?;
        // Sibling blobs-{id}/ from backup_to
        if let Some(name) = backup_sqlite.file_name().and_then(|s| s.to_str()) {
            if let Some(id) = name
                .strip_prefix("vault-backup-")
                .and_then(|s| s.strip_suffix(".sqlite3"))
            {
                if let Some(bak_parent) = backup_sqlite.parent() {
                    let blobs_src = bak_parent.join(format!("blobs-{id}"));
                    if blobs_src.is_dir() {
                        copy_dir(&blobs_src, &staging.join("blobs"))?;
                    }
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o700));
            let _ = fs::set_permissions(&dest_db, fs::Permissions::from_mode(0o600));
        }

        // Verify backup manifest checksum when present (audit re-P0-15).
        if let Some(name) = backup_sqlite.file_name().and_then(|s| s.to_str()) {
            if let Some(id) = name
                .strip_prefix("vault-backup-")
                .and_then(|s| s.strip_suffix(".sqlite3"))
            {
                if let Some(bak_parent) = backup_sqlite.parent() {
                    let man = bak_parent.join(format!("vault-backup-{id}.manifest.json"));
                    if man.exists() {
                        if let Ok(text) = fs::read_to_string(&man) {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                                if let Some(exp) = v.get("sqlite_sha256").and_then(|x| x.as_str()) {
                                    let bytes = fs::read(backup_sqlite)?;
                                    let got =
                                        tv_domain::hash::ContentHash::sha256_bytes(&bytes).hex;
                                    if got != exp {
                                        let _ = fs::remove_dir_all(&staging);
                                        return Err(crate::vault::StoreError::Invalid(format!(
                                            "backup manifest sha256 mismatch: expected {exp}, got {got}"
                                        )));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Open + migrate + full-integrity verify + reproject gate before adopt
        // (audit re-P0-2 / re-P0-5 / re-P0-16).
        {
            let _full_integrity = EnvVarGuard::set("TRACE_VAULT_FULL_INTEGRITY", "1");
            let staged = Vault::open(&staging)?;
            let rep = staged.verify()?;
            let provisional = rep.notes.iter().any(|n| n.contains("provisional=true"));
            if !rep.ok || rep.sqlite_hwm_issues > 0 || rep.raw_hash_mismatches > 0 || provisional {
                drop(staged);
                let _ = fs::remove_dir_all(&staging);
                return Err(crate::vault::StoreError::Invalid(format!(
                    "restore staging verify failed: ok={} hwm={} hash={} provisional={} notes={:?}",
                    rep.ok, rep.sqlite_hwm_issues, rep.raw_hash_mismatches, provisional, rep.notes
                )));
            }
            // Rebuild derived projections, then adapter-level canonical reproject compare
            // against sealed raw (audit re-P0-3).
            if let Err(e) = staged.rebuild_derived() {
                drop(staged);
                let _ = fs::remove_dir_all(&staging);
                return Err(crate::vault::StoreError::Invalid(format!(
                    "restore staging rebuild_derived failed: {e}"
                )));
            }
            if let Err(e) = canonical_reproject(&staged) {
                drop(staged);
                let _ = fs::remove_dir_all(&staging);
                return Err(e);
            }
            let rep2 = staged.verify()?;
            if !rep2.ok {
                drop(staged);
                let _ = fs::remove_dir_all(&staging);
                return Err(crate::vault::StoreError::Invalid(format!(
                    "restore staging post-reproject verify failed: notes={:?}",
                    rep2.notes
                )));
            }
        }

        // Atomic adopt: if dest exists, move aside then swap.
        if dest_root.exists() {
            let backup_old = parent.join(format!(".tv-restore-replaced-{}", Uuid::new_v4()));
            fs::rename(dest_root, &backup_old)?;
            if let Err(e) = fs::rename(&staging, dest_root) {
                // best-effort rollback
                let _ = fs::rename(&backup_old, dest_root);
                let _ = fs::remove_dir_all(&staging);
                return Err(e.into());
            }
            let _ = fs::remove_dir_all(&backup_old);
        } else if let Err(e) = fs::rename(&staging, dest_root) {
            let _ = fs::remove_dir_all(&staging);
            return Err(e.into());
        }
        Ok(dest_root.to_path_buf())
    }

    pub fn gc(&self, dry_run: bool) -> Result<GcReport, crate::vault::StoreError> {
        // Audit re-P0-5: never LIKE-scan or delete files before outbox commit.
        // Liveness from parsed RawPayload::Blob refs; file removal via confined outbox.
        let live = Self::live_blob_hashes(self.conn())?;
        let candidates: Vec<(String, Option<String>)> = {
            let mut stmt = self.conn().prepare("SELECT hash_hex, path FROM blobs")?;
            let mapped = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            mapped
                .filter_map(|x| x.ok())
                .filter(|(hex, _)| !live.contains(hex))
                .collect()
        };
        let temp_files = stray_blob_temp_files(&self.root.join("blobs"))?;
        if dry_run {
            return Ok(GcReport {
                blobs_removed: candidates.len() as u64,
                temp_files_removed: temp_files.len() as u64,
                dry_run: true,
            });
        }
        // Writers hold the vault lock, so no blob write is in flight.
        for path in &temp_files {
            fs::remove_file(path)?;
        }
        let now = now_utc().to_rfc3339();
        self.conn()
            .execute_batch(crate::security::BLOB_DELETE_OUTBOX_DDL)?;
        {
            let tx = self.conn().unchecked_transaction()?;
            for (hex, rel) in &candidates {
                tx.execute(
                    "INSERT OR REPLACE INTO blob_delete_outbox(hash_hex, path, state, enqueued_at, last_error)
                     VALUES (?1,?2,'pending_delete',?3,NULL)",
                    rusqlite::params![hex, rel, now],
                )?;
            }
            tx.commit()?;
        }
        // Post-commit drain (same state machine as provenance deletion).
        let completed = self.drain_blob_delete_outbox()? as u64;
        Ok(GcReport {
            blobs_removed: completed,
            temp_files_removed: temp_files.len() as u64,
            dry_run: false,
        })
    }

    /// Hashes referenced by sealed raw payloads (`RawPayload::Blob` only — not substring).
    fn live_blob_hashes(
        conn: &rusqlite::Connection,
    ) -> Result<std::collections::HashSet<String>, crate::vault::StoreError> {
        use tv_domain::raw::RawPayload;
        let mut live = std::collections::HashSet::new();
        let mut stmt =
            conn.prepare("SELECT payload_json FROM raw_records WHERE payload_json IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            let pj = row?;
            if let Ok(RawPayload::Blob { hash, .. }) = serde_json::from_str::<RawPayload>(&pj) {
                live.insert(hash.hex);
            }
        }
        Ok(live)
    }

    /// Soft retention: mark old quarantined raw records `excluded`
    /// (`parse_reason='retention_policy'`). The payload bytes and blobs stay in
    /// the vault and `verify` still checks them; use `delete` to remove them.
    pub fn retention_quarantine(
        &self,
        older_than_days: u64,
        dry_run: bool,
    ) -> Result<RetentionReport, crate::vault::StoreError> {
        let cutoff = now_utc() - chrono::Duration::days(older_than_days as i64);
        let cutoff_s = cutoff.to_rfc3339();
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM quarantine q
             JOIN raw_records r ON r.id = q.raw_record_id
             WHERE q.created_at < ?1",
            [&cutoff_s],
            |r| r.get(0),
        )?;
        if !dry_run && n > 0 {
            self.conn().execute(
                "UPDATE raw_records SET parse_state='excluded', parse_reason='retention_policy'
                 WHERE id IN (
                   SELECT raw_record_id FROM quarantine WHERE created_at < ?1
                 )",
                [&cutoff_s],
            )?;
        }
        Ok(RetentionReport {
            raw_excluded: n as u64,
            dry_run,
            older_than_days,
            layer: "quarantine_raw".into(),
            out_of_scope: vec![
                "payload bytes and blobs of the excluded records (kept; use delete to remove)"
                    .into(),
                "native provider stores".into(),
                "user exports".into(),
                "unmanaged backups".into(),
                "active non-quarantine raw (use delete --raw-record-id)".into(),
            ],
        })
    }

    pub fn set_config(&self, key: &str, value: &str) -> Result<(), crate::vault::StoreError> {
        self.conn().execute(
            "INSERT INTO vault_config(key, value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    /// Persist a stable install UUID independent of hostname/roots/order.
    pub fn ensure_install_uuid(&self) -> Result<String, crate::vault::StoreError> {
        if let Some(existing) = self.get_config("install_uuid")? {
            if !existing.is_empty() {
                return Ok(existing);
            }
        }
        let id = format!("inst_{}", Uuid::new_v4());
        self.set_config("install_uuid", &id)?;
        Ok(id)
    }

    pub fn get_config(&self, key: &str) -> Result<Option<String>, crate::vault::StoreError> {
        let v = self
            .conn()
            .query_row("SELECT value FROM vault_config WHERE key=?1", [key], |r| {
                r.get(0)
            });
        match v {
            Ok(s) => Ok(Some(s)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list_config(&self) -> Result<Vec<(String, String)>, crate::vault::StoreError> {
        let mut stmt = self
            .conn()
            .prepare("SELECT key, value FROM vault_config ORDER BY key")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }
}

/// `blobs/<fan-out>/.tmp-*` files left by an interrupted atomic write.
fn stray_blob_temp_files(blobs_root: &Path) -> Result<Vec<PathBuf>, crate::vault::StoreError> {
    let mut out = Vec::new();
    let Ok(fanout) = fs::read_dir(blobs_root) else {
        return Ok(out);
    };
    for dir in fanout {
        let dir = dir?;
        if !dir.file_type()?.is_dir() {
            continue;
        }
        for ent in fs::read_dir(dir.path())? {
            let ent = ent?;
            if ent.file_type()?.is_file()
                && ent
                    .file_name()
                    .to_string_lossy()
                    .starts_with(crate::security::TMP_PREFIX)
            {
                out.push(ent.path());
            }
        }
    }
    Ok(out)
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), crate::vault::StoreError> {
    fs::create_dir_all(dst)?;
    crate::security::restrict_owner_dir(dst);
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
            crate::security::restrict_owner_file(&to);
        }
    }
    Ok(())
}
