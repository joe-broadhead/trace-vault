//! Backup, restore, GC, retention operators.

use crate::keys::{self, KeySource, VaultKey};
use crate::security::sync_dir;
use crate::vault::{StoreError, Vault};
use crate::verify::VerifyOptions;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tv_domain::time::now_utc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default)]
pub struct BackupOptions {
    /// Copy the encryption key into the backup (`keys-<id>/master.key`). Off by
    /// default: a backup that carries its key protects nothing on its own.
    pub include_key: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct BackupReport {
    pub backup_id: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub created_at: String,
    pub encryption_enabled: bool,
    /// True when the key was copied into the backup (`--include-key`).
    pub key_included: bool,
    /// Things the operator must act on, e.g. backing up the key separately.
    pub warnings: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct RestoreReport {
    pub restored_to: PathBuf,
    /// The tree that was at `restored_to` before, moved aside and kept
    /// (including any `keys/`). Delete it yourself once the restore is good.
    pub replaced_tree: Option<PathBuf>,
    /// Where the restored vault's in-vault key was copied from.
    pub key_copied_from: Option<String>,
    pub warnings: Vec<String>,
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
    pub fn backup_to(
        &self,
        dest_dir: &Path,
        opts: BackupOptions,
    ) -> Result<BackupReport, StoreError> {
        let mut warnings = Vec::new();
        if dest_dir.exists() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if fs::metadata(dest_dir)?.permissions().mode() & 0o077 != 0 {
                    warnings.push(format!(
                        "backup directory {} is readable by other users; backup files are 0600 but consider chmod 700",
                        dest_dir.display()
                    ));
                }
            }
        } else {
            fs::create_dir_all(dest_dir)?;
            crate::security::restrict_owner_dir(dest_dir);
        }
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
        fs::File::open(&dest)?.sync_all()?;
        // copy blobs dir if present
        let blobs_src = self.root.join("blobs");
        let blobs_copy = dest_dir.join(format!("blobs-{id}"));
        if blobs_src.exists() {
            copy_dir(&blobs_src, &blobs_copy)?;
        }
        // Checksummed manifest, so restore can refuse a damaged copy. Files are
        // hashed by streaming, never read whole into memory.
        let (sqlite_sha256, sqlite_bytes) = sha256_file(&dest)?;
        let mut blob_files = Vec::new();
        if blobs_copy.is_dir() {
            inventory(&blobs_copy, &blobs_copy, &mut blob_files)?;
        }

        // The key is never copied silently, and its absence is never silent.
        let enc = self.encryption_enabled();
        let meta = keys::read_meta(self.conn())?;
        let source = keys::configured_source(&meta).ok();
        let mut key_included = false;
        if enc && opts.include_key {
            let key = self.keys.require_key(self.conn(), &self.root)?;
            let key_dir = dest_dir.join(format!("keys-{id}"));
            fs::create_dir_all(&key_dir)?;
            crate::security::restrict_owner_dir(&key_dir);
            keys::write_new_key_file(&key_dir.join("master.key"), &key)?;
            key_included = true;
            warnings.push(format!(
                "the encryption key is inside this backup ({}): anyone who can read the backup can decrypt it",
                key_dir.display()
            ));
        } else if enc {
            let where_ = source
                .as_ref()
                .map(|s| s.describe(&self.root))
                .unwrap_or_else(|| "unknown".into());
            warnings.push(format!(
                "this backup does not contain the encryption key; back up the key at {where_} separately (or rerun with --include-key) or the backup cannot be restored"
            ));
        } else if opts.include_key {
            warnings.push("encryption is not enabled; there is no key to include".into());
        }
        let manifest = serde_json::json!({
            "kind": "vault_backup_manifest",
            "schema": 3,
            "backup_id": id,
            "created_at": now_utc().to_rfc3339(),
            "sqlite_sha256": sqlite_sha256,
            "sqlite_bytes": sqlite_bytes,
            "encryption_enabled": enc,
            "encryption_key_source": source.as_ref().filter(|_| enc).map(KeySource::label),
            "encryption_key_fingerprint": meta.get("key_fingerprint").filter(|_| enc),
            "encryption_key_included": key_included,
            "blob_files": blob_files,
            "blob_file_count": blob_files.len(),
            "schema_user_version": tv_domain::SCHEMA_USER_VERSION,
            "contract_version": tv_domain::CONTRACT_VERSION,
        });
        let man_path = dest_dir.join(format!("vault-backup-{id}.manifest.json"));
        let body = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| StoreError::Invalid(format!("backup manifest: {e}")))?;
        crate::security::write_file_atomic(&man_path, &body)?;
        sync_dir(dest_dir)?;
        self.audit(
            "backup",
            serde_json::json!({"backup_id": id, "key_included": key_included}),
        )?;
        Ok(BackupReport {
            backup_id: id,
            path: dest,
            bytes: sqlite_bytes,
            created_at: now_utc().to_rfc3339(),
            encryption_enabled: enc,
            key_included,
            warnings,
        })
    }

    /// [`Vault::restore`] run from this open vault: its `keys/master.key` is
    /// one of the key candidates.
    ///
    /// Restoring onto this vault's own root (or a parent or child of it) is
    /// refused, because the adopt step would rename its open database away.
    pub fn restore_from_with_reproject<F>(
        &self,
        backup_sqlite: &Path,
        dest_root: &Path,
        canonical_reproject: F,
    ) -> Result<RestoreReport, StoreError>
    where
        F: FnMut(&Vault) -> Result<(), StoreError>,
    {
        refuse_overlap(&self.root, dest_root)?;
        Self::restore(
            backup_sqlite,
            dest_root,
            Some(&self.root),
            canonical_reproject,
        )
    }

    /// Restore into `dest_root` via a staging directory: verify (full
    /// integrity), rebuild, run `canonical_reproject`, then adopt atomically.
    /// No vault other than the staged copy and an existing destination is
    /// opened or locked.
    ///
    /// - A failed check discards the staging tree; `dest_root` is untouched.
    /// - An existing `dest_root` is moved aside and kept, never deleted; the
    ///   report names it. Its `keys/` stays in it. A writer holding its
    ///   `vault.lock` makes the restore [`StoreError::Busy`] before anything
    ///   moves.
    /// - A vault encrypted with an in-vault key gets that key copied in from
    ///   the backup (`--include-key`), the replaced tree, or
    ///   `key_search_root`'s `keys/master.key` (only read), whichever matches
    ///   the restored vault's pinned fingerprint.
    pub fn restore<F>(
        backup_sqlite: &Path,
        dest_root: &Path,
        key_search_root: Option<&Path>,
        mut canonical_reproject: F,
    ) -> Result<RestoreReport, StoreError>
    where
        F: FnMut(&Vault) -> Result<(), StoreError>,
    {
        if !backup_sqlite.exists() {
            return Err(StoreError::NotFound(backup_sqlite.display().to_string()));
        }
        let parent = dest_root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;
        let backup_id = backup_sqlite
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|n| n.strip_prefix("vault-backup-"))
            .and_then(|n| n.strip_suffix(".sqlite3"))
            .map(str::to_string);
        let bak_parent = backup_sqlite.parent().map(Path::to_path_buf);

        // A backup whose database no longer matches its manifest was damaged
        // after it was written; refuse it before staging anything.
        if let (Some(id), Some(bp)) = (&backup_id, &bak_parent) {
            let man = bp.join(format!("vault-backup-{id}.manifest.json"));
            if let Ok(text) = fs::read_to_string(&man) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(exp) = v.get("sqlite_sha256").and_then(|x| x.as_str()) {
                        let (got, _) = sha256_file(backup_sqlite)?;
                        if got != exp {
                            return Err(StoreError::Invalid(format!(
                                "backup manifest sha256 mismatch: expected {exp}, got {got}"
                            )));
                        }
                    }
                }
            }
        }

        let staging = parent.join(format!(".tv-restore-staging-{}", Uuid::new_v4()));
        fs::create_dir_all(&staging)?;
        crate::security::restrict_owner_dir(&staging);
        let result = (|| -> Result<Option<String>, StoreError> {
            let dest_db = staging.join("vault.sqlite3");
            fs::copy(backup_sqlite, &dest_db)?;
            crate::security::restrict_owner_file(&dest_db);
            // Sibling blobs-{id}/ from backup_to
            if let (Some(id), Some(bp)) = (&backup_id, &bak_parent) {
                let blobs_src = bp.join(format!("blobs-{id}"));
                if blobs_src.is_dir() {
                    copy_dir(&blobs_src, &staging.join("blobs"))?;
                }
            }
            let staged = Vault::open(&staging)?;
            let key_copied_from = Self::carry_vault_key(
                &staged,
                dest_root,
                key_search_root,
                &backup_id,
                &bak_parent,
            )?;
            staged.keys.clear();

            // Nothing is adopted until the staged copy passes a full-integrity
            // verify. A provisional source manifest marks an observation that
            // was still in progress when the backup was taken, so the copy is
            // not a complete record of that source.
            let full = VerifyOptions {
                full_integrity: true,
            };
            let rep = staged.verify_with(&full)?;
            let provisional = rep.notes.iter().any(|n| n.contains("provisional=true"));
            if !rep.ok || rep.sqlite_hwm_issues > 0 || rep.raw_hash_mismatches > 0 || provisional {
                return Err(StoreError::Invalid(format!(
                    "restore staging verify failed: ok={} hwm={} hash={} provisional={} notes={:?}",
                    rep.ok, rep.sqlite_hwm_issues, rep.raw_hash_mismatches, provisional, rep.notes
                )));
            }
            // Rebuild the derived projections, then have the adapters re-parse
            // the raw records and compare with the canonical rows: a backup
            // whose canonical layer drifted from its raw evidence is refused.
            staged.rebuild_derived().map_err(|e| {
                StoreError::Invalid(format!("restore staging rebuild_derived failed: {e}"))
            })?;
            canonical_reproject(&staged)?;
            let rep2 = staged.verify_with(&full)?;
            if !rep2.ok {
                return Err(StoreError::Invalid(format!(
                    "restore staging post-reproject verify failed: notes={:?}",
                    rep2.notes
                )));
            }
            drop(staged);
            sync_tree(&staging)?;
            Ok(key_copied_from)
        })();
        let key_copied_from = match result {
            Ok(k) => k,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(e);
            }
        };

        // Atomic adopt: move an existing destination aside (kept), then swap.
        // An empty directory holds nothing to keep.
        if dest_root.is_dir() && fs::read_dir(dest_root)?.next().is_none() {
            fs::remove_dir(dest_root)?;
        }
        let mut warnings = Vec::new();
        let replaced_tree = if dest_root.exists() {
            let _dest_lock = match lock_existing_vault(dest_root) {
                Ok(lock) => lock,
                Err(e) => {
                    let _ = fs::remove_dir_all(&staging);
                    return Err(e);
                }
            };
            let name = dest_root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "vault".into());
            let aside = parent.join(format!(
                "{name}.pre-restore-{}",
                &Uuid::new_v4().simple().to_string()[..8]
            ));
            if let Err(e) = fs::rename(dest_root, &aside) {
                let _ = fs::remove_dir_all(&staging);
                return Err(e.into());
            }
            if let Err(e) = fs::rename(&staging, dest_root) {
                // Put the original back; nothing was lost.
                let _ = fs::rename(&aside, dest_root);
                let _ = fs::remove_dir_all(&staging);
                return Err(e.into());
            }
            warnings.push(format!(
                "the previous contents of {} were kept at {}; delete them once the restore is verified",
                dest_root.display(),
                aside.display()
            ));
            Some(aside)
        } else {
            if let Err(e) = fs::rename(&staging, dest_root) {
                let _ = fs::remove_dir_all(&staging);
                return Err(e.into());
            }
            None
        };
        sync_dir(&parent)?;
        Ok(RestoreReport {
            restored_to: dest_root.to_path_buf(),
            replaced_tree,
            key_copied_from,
            warnings,
        })
    }

    /// Give a staged vault its in-vault key when it was encrypted with one.
    /// Candidates, in order: the backup's `keys-<id>/`, the destination being
    /// replaced, and `key_search_root`. Only a key matching the staged vault's
    /// pinned fingerprint is copied.
    fn carry_vault_key(
        staged: &Vault,
        dest_root: &Path,
        key_search_root: Option<&Path>,
        backup_id: &Option<String>,
        bak_parent: &Option<PathBuf>,
    ) -> Result<Option<String>, StoreError> {
        let meta = keys::read_meta(staged.conn())?;
        if meta.get("enabled").map(String::as_str) != Some("1")
            || keys::configured_source(&meta)? != KeySource::Vault
        {
            return Ok(None);
        }
        let target = keys::vault_key_path(&staged.root);
        if target.exists() {
            return Ok(None);
        }
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        if let (Some(id), Some(bp)) = (backup_id, bak_parent) {
            candidates.push((
                "backup".into(),
                bp.join(format!("keys-{id}")).join("master.key"),
            ));
        }
        candidates.push(("replaced vault".into(), keys::vault_key_path(dest_root)));
        if let Some(root) = key_search_root {
            candidates.push(("vault".into(), keys::vault_key_path(root)));
        }
        let pinned = meta.get("key_fingerprint");
        for (label, path) in candidates {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(key) = VaultKey::parse(&bytes) else {
                continue;
            };
            if pinned.is_some_and(|p| p != key.fingerprint()) {
                continue;
            }
            keys::write_new_key_file(&target, &key)?;
            return Ok(Some(format!("{label} ({})", path.display())));
        }
        if std::env::var_os(keys::KEY_FILE_ENV).is_some() {
            return Ok(None);
        }
        let searched = match key_search_root {
            Some(root) => format!("the backup, the destination, or {}", root.display()),
            None => "the backup or the destination".into(),
        };
        Err(StoreError::Invalid(format!(
            "the backup is encrypted with an in-vault key (fingerprint {}) and no matching key was found in {searched}. Restore keys/master.key from your key backup into the destination, or set {}.",
            pinned.map(|p| keys::short_fingerprint(p)).unwrap_or("unpinned"),
            keys::KEY_FILE_ENV
        )))
    }

    pub fn gc(&self, dry_run: bool) -> Result<GcReport, StoreError> {
        // Liveness comes from parsed RawPayload::Blob refs, never a LIKE scan,
        // which could match a hash inside unrelated text. Files are removed only
        // through the confined outbox, after its rows commit.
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
    ) -> Result<std::collections::HashSet<String>, StoreError> {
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
    ) -> Result<RetentionReport, StoreError> {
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

    pub fn set_config(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO vault_config(key, value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    /// Persist a stable install UUID independent of hostname/roots/order.
    pub fn ensure_install_uuid(&self) -> Result<String, StoreError> {
        if let Some(existing) = self.get_config("install_uuid")? {
            if !existing.is_empty() {
                return Ok(existing);
            }
        }
        let id = format!("inst_{}", Uuid::new_v4());
        self.set_config("install_uuid", &id)?;
        Ok(id)
    }

    pub fn get_config(&self, key: &str) -> Result<Option<String>, StoreError> {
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

    pub fn list_config(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut stmt = self
            .conn()
            .prepare("SELECT key, value FROM vault_config ORDER BY key")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }
}

/// `blobs/<fan-out>/.tmp-*` files left by an interrupted atomic write.
fn stray_blob_temp_files(blobs_root: &Path) -> Result<Vec<PathBuf>, StoreError> {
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

fn copy_dir(src: &Path, dst: &Path) -> Result<(), StoreError> {
    fs::create_dir_all(dst)?;
    crate::security::restrict_owner_dir(dst);
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(crate::security::TMP_PREFIX)
        {
            fs::copy(entry.path(), &to)?;
            crate::security::restrict_owner_file(&to);
            fs::File::open(&to)?.sync_all()?;
        }
    }
    sync_dir(dst)?;
    Ok(())
}

/// SHA-256 and length of a file, read in chunks (never the whole file).
fn sha256_file(path: &Path) -> Result<(String, u64), StoreError> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut n = 0u64;
    loop {
        let read = f.read(&mut buf)?;
        if read == 0 {
            break;
        }
        h.update(&buf[..read]);
        n += read as u64;
    }
    Ok((hex::encode(h.finalize()), n))
}

/// `{path, sha256, bytes}` for every file under `dir`, relative to `root`.
fn inventory(dir: &Path, root: &Path, out: &mut Vec<serde_json::Value>) -> Result<(), StoreError> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for ent in entries {
        let p = ent.path();
        if ent.file_type()?.is_dir() {
            inventory(&p, root, out)?;
        } else {
            let (sha, bytes) = sha256_file(&p)?;
            let rel = p.strip_prefix(root).unwrap_or(&p);
            out.push(serde_json::json!({
                "path": rel.display().to_string(),
                "sha256": sha,
                "bytes": bytes,
            }));
        }
    }
    Ok(())
}

/// fsync every file and directory under `dir`, so a rename that publishes the
/// tree cannot expose unwritten data after a crash.
fn sync_tree(dir: &Path) -> Result<(), StoreError> {
    for ent in fs::read_dir(dir)? {
        let ent = ent?;
        if ent.file_type()?.is_dir() {
            sync_tree(&ent.path())?;
        } else {
            fs::File::open(ent.path())?.sync_all()?;
        }
    }
    sync_dir(dir)?;
    Ok(())
}

fn resolve_lexically(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            resolve_lexically(parent).join(name)
        }
        _ => std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// Restoring onto the vault that runs the restore (or a directory containing
/// it, or one inside it) would rename its open database away.
fn refuse_overlap(helper_root: &Path, dest_root: &Path) -> Result<(), StoreError> {
    let helper = resolve_lexically(helper_root);
    let dest = resolve_lexically(dest_root);
    if helper.starts_with(&dest) || dest.starts_with(&helper) {
        return Err(StoreError::Invalid(format!(
            "refusing to restore to {}: it overlaps the vault running the restore ({}), whose open database it would move. Restore to a path outside that vault.",
            dest_root.display(),
            helper_root.display()
        )));
    }
    Ok(())
}

/// Hold the destination's writer lock while it is moved aside, so a running
/// sync cannot keep writing into the replaced tree. Windows cannot rename a
/// directory with an open file in it, so there the lock is only probed.
///
/// One attempt: a writer holding it makes the restore [`StoreError::Busy`]
/// (exit 75) before anything is moved, and the operator retries.
fn lock_existing_vault(root: &Path) -> Result<Option<fs::File>, StoreError> {
    let lock_path = root.join("vault.lock");
    if !lock_path.exists() {
        return Ok(None);
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)?;
    match fs2::FileExt::try_lock_exclusive(&f) {
        Ok(()) => {}
        Err(err) if err.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            return Err(StoreError::Busy {
                lock_path,
                waited: std::time::Duration::ZERO,
            });
        }
        Err(err) => return Err(err.into()),
    }
    if cfg!(windows) {
        return Ok(None);
    }
    Ok(Some(f))
}
