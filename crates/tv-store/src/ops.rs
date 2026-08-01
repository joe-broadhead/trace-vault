//! Backup, restore, GC, retention operators.

use crate::vault::Vault;
use std::fs;
use std::path::{Path, PathBuf};
use tv_domain::time::now_utc;
use uuid::Uuid;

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
    pub dry_run: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct RetentionReport {
    pub raw_tombstoned: u64,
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
        // copy blobs dir if present
        let blobs_src = self.root.join("blobs");
        if blobs_src.exists() {
            copy_dir(&blobs_src, &dest_dir.join(format!("blobs-{id}")))?;
        }
        let meta = fs::metadata(&dest)?;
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
    pub fn restore_from(
        &self,
        backup_sqlite: &Path,
        dest_root: &Path,
    ) -> Result<PathBuf, crate::vault::StoreError> {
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

        // Open + migrate + verify before adopt
        {
            let staged = Vault::open(&staging)?;
            let rep = staged.verify()?;
            if !rep.ok {
                drop(staged);
                let _ = fs::remove_dir_all(&staging);
                return Err(crate::vault::StoreError::Invalid(format!(
                    "restore staging verify failed: notes={:?}",
                    rep.notes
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
        if dry_run {
            let n: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM blobs b
                 WHERE NOT EXISTS (
                   SELECT 1 FROM raw_records r WHERE r.payload_json LIKE '%' || b.hash_hex || '%'
                 )",
                [],
                |r| r.get(0),
            )?;
            return Ok(GcReport {
                blobs_removed: n as u64,
                dry_run: true,
            });
        }
        // use blob store helper via re-open path
        let removed = {
            // inline simple GC using conn
            let mut stmt = self.conn().prepare(
                "SELECT hash_hex, path FROM blobs b
                 WHERE NOT EXISTS (
                   SELECT 1 FROM raw_records r WHERE r.payload_json LIKE '%' || b.hash_hex || '%'
                 )",
            )?;
            let rows: Vec<(String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .filter_map(|x| x.ok())
                .collect();
            let mut removed = 0u64;
            for (hex, rel) in rows {
                let path = self.root.join("blobs").join(&rel);
                if path.exists() {
                    let _ = fs::remove_file(path);
                }
                self.conn()
                    .execute("DELETE FROM blobs WHERE hash_hex=?1", [&hex])?;
                removed += 1;
            }
            removed
        };
        Ok(GcReport {
            blobs_removed: removed,
            dry_run: false,
        })
    }

    /// Soft retention: mark old quarantined raw as excluded (does not delete evidence by default).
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
            raw_tombstoned: n as u64,
            dry_run,
            older_than_days,
            layer: "quarantine_raw".into(),
            out_of_scope: vec![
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

fn copy_dir(src: &Path, dst: &Path) -> Result<(), crate::vault::StoreError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}
