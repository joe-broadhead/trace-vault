//! The vault handle: opening (writer or read-only), locking, and the batch
//! commit that is the only writer of the evidence tables.

use crate::blob::BlobStore;
use crate::migrate::{migrate, MigrateError};
use crate::verify::{self, VerifyOptions, VerifyReport};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tv_domain::canonical::CanonicalEmission;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, RawPayload, RawRecordEnvelope};
use tv_domain::source::{IngestStats, Installation, RunState, SourceCursor, SourceObject};
use tv_domain::time::now_utc;
use tv_domain::{CONTRACT_VERSION, SCHEMA_USER_VERSION};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migrate: {0}")]
    Migrate(#[from] MigrateError),
    #[error("blob: {0}")]
    Blob(#[from] crate::blob::BlobError),
    /// Another process held `vault.lock` for the whole lock timeout.
    #[error(
        "vault is busy: another trace-vault process holds {} (waited {:.1}s)",
        lock_path.display(),
        waited.as_secs_f64()
    )]
    Busy {
        lock_path: PathBuf,
        waited: Duration,
    },
    /// A read-only open found a schema older than this build. Readers never
    /// migrate; a write command upgrades the vault.
    #[error(
        "vault schema user_version={found} is older than this build ({supported}); \
         run any write command (for example `trace-vault sync`) once to upgrade it"
    )]
    SchemaUpgradeRequired { found: i32, supported: i32 },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid: {0}")]
    Invalid(String),
}

pub struct Vault {
    pub root: PathBuf,
    pub db_path: PathBuf,
    conn: Connection,
    /// The held `vault.lock` for a writer; `None` for a read-only handle.
    lock_file: Option<fs::File>,
    /// Encryption key, loaded on first use and checked against the pin.
    pub(crate) keys: crate::keys::KeyRing,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VaultStatus {
    pub root: PathBuf,
    pub contract_version: String,
    pub schema_user_version: i32,
    pub installations: i64,
    pub sources: i64,
    pub raw_records: i64,
    pub sessions: i64,
    pub events: i64,
    pub blobs: i64,
    pub quarantine: i64,
    pub last_run_id: Option<String>,
    pub last_run_state: Option<String>,
    /// Newest committed cursor time per provider. O(sources), not a table scan.
    /// Empty when no cursor has been committed. Absent from older JSON.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_watermarks: BTreeMap<String, String>,
}

/// Add this batch's inserts to the meta count cache. Missing keys are seeded
/// from zero plus the delta. This does not scan the evidence tables.
fn meta_i64(tx: &Connection, key: &str) -> Result<Option<i64>, StoreError> {
    let value: Option<String> = tx
        .query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(value.and_then(|text| text.parse().ok()))
}

fn put_meta_i64(tx: &Connection, key: &str, value: i64) -> Result<(), StoreError> {
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
        params![key, value.to_string()],
    )?;
    Ok(())
}

fn add_meta_i64(tx: &Connection, key: &str, delta: i64) -> Result<(), StoreError> {
    let next = meta_i64(tx, key)?.unwrap_or(0).saturating_add(delta);
    put_meta_i64(tx, key, next)
}

fn bump_status_cache(tx: &Connection, inserted: u64, quarantined: u64) -> Result<(), StoreError> {
    add_meta_i64(tx, "stats.raw_records", inserted as i64)?;
    add_meta_i64(tx, "stats.quarantine", quarantined as i64)?;
    for key in [
        "stats.sources",
        "stats.installations",
        "stats.sessions",
        "stats.events",
        "stats.blobs",
    ] {
        if meta_i64(tx, key)?.is_none() {
            put_meta_i64(tx, key, 0)?;
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('stats.updated_at', ?1)",
        params![now_utc().to_rfc3339()],
    )?;
    Ok(())
}

/// How long a writer waits for `vault.lock` before it reports the vault busy.
pub const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest pause between two attempts to take `vault.lock`.
const LOCK_POLL_MAX: Duration = Duration::from_millis(200);

/// Take the exclusive writer lock, polling until `timeout` has elapsed.
///
/// The lock is an OS file lock, so the kernel releases it when the holder
/// exits, even after `kill -9`. A zero timeout makes a single attempt.
fn acquire_lock(root: &Path, timeout: Duration) -> Result<fs::File, StoreError> {
    let lock_path = root.join("vault.lock");
    let lock_file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)?;
    let contended = fs2::lock_contended_error().raw_os_error();
    let started = Instant::now();
    let mut pause = Duration::from_millis(10);
    loop {
        match fs2::FileExt::try_lock_exclusive(&lock_file) {
            Ok(()) => return Ok(lock_file),
            Err(err) if err.raw_os_error() == contended => {
                let waited = started.elapsed();
                if waited >= timeout {
                    return Err(StoreError::Busy { lock_path, waited });
                }
                std::thread::sleep(pause.min(timeout - waited));
                pause = (pause * 2).min(LOCK_POLL_MAX);
            }
            Err(err) => return Err(StoreError::Io(err)),
        }
    }
}

impl Vault {
    /// Create the vault if needed and open it for writing. Waits up to
    /// [`DEFAULT_LOCK_TIMEOUT`] for `vault.lock`.
    pub fn init(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::init_with_lock_timeout(root, DEFAULT_LOCK_TIMEOUT)
    }

    /// [`Vault::init`] with an explicit wait for `vault.lock`.
    pub fn init_with_lock_timeout(
        root: impl AsRef<Path>,
        lock_timeout: Duration,
    ) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
        }
        let db_path = root.join("vault.sqlite3");
        let lock_file = acquire_lock(&root, lock_timeout)?;

        let conn = Connection::open(&db_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600));
        }
        migrate(&conn)?;
        let _ = BlobStore::open(&root)?;
        Ok(Self {
            root,
            db_path,
            conn,
            lock_file: Some(lock_file),
            keys: Default::default(),
        })
    }

    /// Open an existing vault for writing. Waits up to
    /// [`DEFAULT_LOCK_TIMEOUT`] for `vault.lock`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with_lock_timeout(root, DEFAULT_LOCK_TIMEOUT)
    }

    /// Open an existing vault for writing: take `vault.lock` (waiting up to
    /// `lock_timeout`, then [`StoreError::Busy`]), migrate, and retry pending
    /// blob removals.
    pub fn open_with_lock_timeout(
        root: impl AsRef<Path>,
        lock_timeout: Duration,
    ) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        let db_path = root.join("vault.sqlite3");
        if !db_path.exists() {
            return Err(StoreError::NotFound(db_path.display().to_string()));
        }
        let lock_file = acquire_lock(&root, lock_timeout)?;
        let conn = Connection::open(&db_path)?;
        migrate(&conn)?;
        let _ = BlobStore::open(&root)?;
        let v = Self {
            root,
            db_path,
            conn,
            lock_file: Some(lock_file),
            keys: Default::default(),
        };
        // Retry blob file removals a crashed deletion left pending: the
        // database rows are already gone, so the files must follow.
        let _ = v.drain_blob_delete_outbox();
        Ok(v)
    }

    /// Open an existing vault for reading only.
    ///
    /// Takes no `vault.lock`, so it works while a writer such as `sync` holds
    /// the lock: WAL lets a reader see the last committed state. SQLite is
    /// opened read-only, the schema is never migrated, and the blob-delete
    /// outbox is not drained. A schema older than this build returns
    /// [`StoreError::SchemaUpgradeRequired`]; a newer one fails closed.
    pub fn open_read_only(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        let db_path = root.join("vault.sqlite3");
        if !db_path.exists() {
            return Err(StoreError::NotFound(db_path.display().to_string()));
        }
        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let found: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > SCHEMA_USER_VERSION {
            return Err(MigrateError::NewerSchema {
                found,
                supported: SCHEMA_USER_VERSION,
            }
            .into());
        }
        if found < SCHEMA_USER_VERSION {
            return Err(StoreError::SchemaUpgradeRequired {
                found,
                supported: SCHEMA_USER_VERSION,
            });
        }
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA trusted_schema = OFF;
             PRAGMA query_only = ON;",
        )?;
        Ok(Self {
            root,
            db_path,
            conn,
            lock_file: None,
            keys: Default::default(),
        })
    }

    /// True when this handle came from [`Vault::open_read_only`].
    pub fn is_read_only(&self) -> bool {
        self.lock_file.is_none()
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Entity counts from the meta cache, recounting only when the cache is
    /// missing. [`Vault::status_exact`] always recounts.
    pub fn status(&self) -> Result<VaultStatus, StoreError> {
        // Exact COUNT(*) on multi-GB vaults can take minutes, so prefer the
        // meta cache that every batch commit keeps current.
        if let Some(cached) = self.status_from_meta_cache()? {
            return Ok(cached);
        }
        let st = self.status_exact()?;
        // A read-only handle cannot refresh the cache; the next writer will.
        if !self.is_read_only() {
            let _ = self.write_status_meta_cache(&st);
        }
        Ok(st)
    }

    /// Full-table COUNT status (may be slow on multi‑GB vaults).
    pub fn status_exact(&self) -> Result<VaultStatus, StoreError> {
        let count = |table: &str| -> Result<i64, StoreError> {
            Ok(self
                .conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
        };
        let last: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT id, state FROM ingest_runs ORDER BY started_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(VaultStatus {
            root: self.root.clone(),
            contract_version: CONTRACT_VERSION.into(),
            schema_user_version: SCHEMA_USER_VERSION,
            installations: count("installations")?,
            sources: count("source_objects")?,
            raw_records: count("raw_records")?,
            sessions: count("sessions")?,
            events: count("events")?,
            blobs: count("blobs")?,
            quarantine: count("quarantine")?,
            last_run_id: last.as_ref().map(|x| x.0.clone()),
            last_run_state: last.map(|x| x.1),
            provider_watermarks: self.provider_watermarks()?,
        })
    }

    fn status_from_meta_cache(&self) -> Result<Option<VaultStatus>, StoreError> {
        let get = |k: &str| -> Result<Option<i64>, StoreError> {
            let v: Option<String> = self
                .conn
                .query_row("SELECT value FROM meta WHERE key=?1", [k], |r| r.get(0))
                .optional()?;
            Ok(v.and_then(|s| s.parse().ok()))
        };
        let Some(raw_records) = get("stats.raw_records")? else {
            return Ok(None);
        };
        let Some(sources) = get("stats.sources")? else {
            return Ok(None);
        };
        let last: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT id, state FROM ingest_runs ORDER BY started_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(Some(VaultStatus {
            root: self.root.clone(),
            contract_version: CONTRACT_VERSION.into(),
            schema_user_version: SCHEMA_USER_VERSION,
            installations: get("stats.installations")?.unwrap_or(0),
            sources,
            raw_records,
            sessions: get("stats.sessions")?.unwrap_or(0),
            events: get("stats.events")?.unwrap_or(0),
            blobs: get("stats.blobs")?.unwrap_or(0),
            quarantine: get("stats.quarantine")?.unwrap_or(0),
            last_run_id: last.as_ref().map(|x| x.0.clone()),
            last_run_state: last.map(|x| x.1),
            provider_watermarks: self.provider_watermarks()?,
        }))
    }

    /// Latest `source_cursors.updated_at` per provider. One row per source.
    fn provider_watermarks(&self) -> Result<BTreeMap<String, String>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT o.provider, MAX(c.updated_at)
             FROM source_cursors c
             JOIN source_objects o ON o.id = c.source_id
             GROUP BY o.provider",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (provider, at) = row?;
            out.insert(provider, at);
        }
        Ok(out)
    }

    fn write_status_meta_cache(&self, st: &VaultStatus) -> Result<(), StoreError> {
        let put = |k: &str, v: i64| -> Result<(), StoreError> {
            self.conn.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                params![k, v.to_string()],
            )?;
            Ok(())
        };
        put("stats.installations", st.installations)?;
        put("stats.sources", st.sources)?;
        put("stats.raw_records", st.raw_records)?;
        put("stats.sessions", st.sessions)?;
        put("stats.events", st.events)?;
        put("stats.blobs", st.blobs)?;
        put("stats.quarantine", st.quarantine)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('stats.updated_at', ?1)",
            params![now_utc().to_rfc3339()],
        )?;
        Ok(())
    }

    /// Refresh cached entity counts (call after ingest run / rebuild).
    pub fn refresh_status_cache(&self) -> Result<VaultStatus, StoreError> {
        let st = self.status_exact()?;
        self.write_status_meta_cache(&st)?;
        Ok(st)
    }

    /// Drop cached counts so the next `status()` recounts.
    ///
    /// Not used after a normal batch. Redaction shrinks the graph in ways a
    /// batch delta cannot express, so that path still recounts once.
    pub(crate) fn invalidate_status_meta_cache(&self) {
        let _ = self
            .conn
            .execute("DELETE FROM meta WHERE key LIKE 'stats.%'", []);
    }

    pub fn upsert_installation(&self, inst: &Installation) -> Result<(), StoreError> {
        // The installation id is a stable per-vault UUID, so this row is
        // inserted once and updated thereafter. Union roots across calls: a
        // vault that ingests a new `--root` *later* (e.g. `ingest --root ~/.pi`
        // today, `--root ~/.claude` tomorrow) must still report every root it
        // tracks, or `known_roots`/`sync` would silently miss the new one.
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT roots_json FROM installations WHERE id=?1",
                params![inst.id],
                |r| r.get(0),
            )
            .optional()?;
        let mut roots: Vec<PathBuf> = existing
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        for root in &inst.roots {
            if !roots.contains(root) {
                roots.push(root.clone());
            }
        }
        self.conn.execute(
            "INSERT INTO installations(id, fingerprint, hostname, username, roots_json, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET fingerprint=excluded.fingerprint,
                                           roots_json=excluded.roots_json",
            params![
                inst.id,
                inst.fingerprint,
                inst.hostname,
                inst.username,
                serde_json::to_string(&roots).unwrap(),
                inst.created_at
            ],
        )?;
        Ok(())
    }

    /// Record hostname and username without merging this call's roots.
    ///
    /// Clearing `inst.roots` and calling [`Self::upsert_installation`] would
    /// still overwrite the observational fingerprint. On conflict only hostname
    /// and username change. On insert, `roots_json` is `[]`.
    pub fn upsert_installation_preserving_roots(
        &self,
        inst: &Installation,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO installations(id, fingerprint, hostname, username, roots_json, created_at)
             VALUES (?1,?2,?3,?4,'[]',?5)
             ON CONFLICT(id) DO UPDATE SET hostname=excluded.hostname,
                                           username=excluded.username",
            params![
                inst.id,
                inst.fingerprint,
                inst.hostname,
                inst.username,
                inst.created_at
            ],
        )?;
        Ok(())
    }

    /// Every root this vault has recorded across its installations, deduplicated,
    /// sorted, and restricted to paths that still exist.
    ///
    /// This is what `trace-vault sync` (and `context-pack --refresh`) re-ingests
    /// by default: exactly the stores this vault already tracks, so a refresh
    /// never walks a directory the user did not explicitly ingest.
    pub fn known_roots(&self) -> Result<Vec<PathBuf>, StoreError> {
        let mut stmt = self.conn.prepare("SELECT roots_json FROM installations")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for row in rows {
            let roots: Vec<PathBuf> = serde_json::from_str(&row?).unwrap_or_default();
            for root in roots {
                if root.exists() && seen.insert(root.clone()) {
                    out.push(root);
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Upsert a source and return the **authoritative** source id.
    /// When (installation, provider, path) already exists under a different id,
    /// that existing id is reused so callers must replace `src.id` with the result.
    pub fn upsert_source(&self, src: &SourceObject) -> Result<String, StoreError> {
        let path_s = src.path.display().to_string();
        // Prefer path match (stable across id formula changes), then portable_path.
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM source_objects
                 WHERE installation_id=?1 AND provider=?2 AND path=?3",
                params![src.installation_id, src.provider, path_s],
                |r| r.get(0),
            )
            .optional()?
            .or_else(|| {
                self.conn
                    .query_row(
                        "SELECT id FROM source_objects
                         WHERE installation_id=?1 AND provider=?2 AND portable_path=?3",
                        params![src.installation_id, src.provider, src.portable_path],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
            });
        let id = existing_id.unwrap_or_else(|| src.id.clone());
        self.conn.execute(
            "INSERT INTO source_objects(id, installation_id, provider, kind, path, portable_path,
             schema_fingerprint, generation, size_bytes, mtime_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(id) DO UPDATE SET
               schema_fingerprint=excluded.schema_fingerprint,
               generation=excluded.generation,
               size_bytes=excluded.size_bytes,
               mtime_ms=excluded.mtime_ms,
               path=excluded.path,
               portable_path=excluded.portable_path",
            params![
                id,
                src.installation_id,
                src.provider,
                source_kind_str(&src.kind),
                path_s,
                src.portable_path,
                src.schema_fingerprint,
                src.generation as i64,
                src.size_bytes.map(|x| x as i64),
                src.mtime_ms
            ],
        )?;
        Ok(id)
    }

    pub fn get_cursor(&self, source_id: &str) -> Result<SourceCursor, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT position, generation, content_fingerprint FROM source_cursors WHERE source_id=?1",
                [source_id],
                |r| {
                    Ok(SourceCursor {
                        position: r.get(0)?,
                        generation: r.get::<_, i64>(1)? as u64,
                        content_fingerprint: r.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_else(SourceCursor::start))
    }

    pub fn begin_run(&self, config_json: &str) -> Result<String, StoreError> {
        let id = Uuid::new_v4().to_string();
        let stats = serde_json::to_string(&IngestStats::default()).unwrap();
        self.conn.execute(
            "INSERT INTO ingest_runs(id, state, started_at, finished_at, stats_json, error, config_json)
             VALUES (?1, ?2, ?3, NULL, ?4, NULL, ?5)",
            params![
                id,
                format!("{:?}", RunState::Running).to_ascii_lowercase(),
                now_utc().to_rfc3339(),
                stats,
                config_json
            ],
        )?;
        Ok(id)
    }

    pub fn finish_run(
        &self,
        run_id: &str,
        state: RunState,
        stats: &IngestStats,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE ingest_runs SET state=?1, finished_at=?2, stats_json=?3, error=?4 WHERE id=?5",
            params![
                format!("{state:?}").to_ascii_lowercase(),
                now_utc().to_rfc3339(),
                serde_json::to_string(stats).unwrap(),
                error,
                run_id
            ],
        )?;
        // Keep status() O(1) for multi‑GB vaults (soak / operator).
        let _ = self.refresh_status_cache();
        Ok(())
    }

    /// Test shorthand for [`Self::commit_batch_with_opts`] without force-rescan.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_batch(
        &mut self,
        run_id: &str,
        source_id: &str,
        batch_index: u32,
        cursor_before: &SourceCursor,
        cursor_after: &SourceCursor,
        records: &[RawRecordEnvelope],
        emissions: &[CanonicalEmission],
        inline_threshold: usize,
    ) -> Result<IngestStats, StoreError> {
        self.commit_batch_with_opts(
            run_id,
            source_id,
            batch_index,
            cursor_before,
            cursor_after,
            records,
            emissions,
            inline_threshold,
            false,
        )
    }

    /// Commit one batch atomically: raw records + optional emissions + cursor.
    /// The only writer of evidence tables.
    ///
    /// `force_rescan`: lift tombstones for re-observed raw ids (explicit privacy override).
    #[allow(clippy::too_many_arguments)]
    pub fn commit_batch_with_opts(
        &mut self,
        run_id: &str,
        source_id: &str,
        batch_index: u32,
        cursor_before: &SourceCursor,
        cursor_after: &SourceCursor,
        records: &[RawRecordEnvelope],
        emissions: &[CanonicalEmission],
        inline_threshold: usize,
        force_rescan: bool,
    ) -> Result<IngestStats, StoreError> {
        #[cfg(feature = "fault-inject")]
        injected_commit_failure(batch_index)?;
        // Fail closed before writing anything when encryption is enabled and
        // the key is missing or does not match the vault's pinned fingerprint.
        let key = self.active_key()?;
        let tx = self.conn.unchecked_transaction()?;
        let mut stats = IngestStats::default();
        // Blob-promoted records under encryption: their SQLite copies (raw
        // native_json, event payloads, tool metadata) are sealed (ADR 0012).
        let mut sealed_raws: std::collections::HashMap<String, SealedRaw> =
            std::collections::HashMap::new();
        let mut restored_raws = 0u64;
        // Raw ids quarantined specifically as JSONL mid-file rewrites. A rewrite
        // must be detectable rather than silently absorbed, and copied history
        // must not be double-counted as unique executions, so these produce no
        // canonical executions (events/occurrences): their emissions are skipped.
        let mut rewrite_quarantined_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let raw_ids: Vec<String> = records
            .iter()
            .map(|r| {
                tv_domain::ids::raw_record_id(
                    &r.coordinate.installation_id,
                    &r.coordinate.source_id,
                    &r.coordinate.coordinate,
                    &r.content_hash,
                )
                .into_string()
            })
            .collect();

        for (i, rec) in records.iter().enumerate() {
            stats.observed += 1;
            let raw_id = raw_ids[i].clone();
            let inline_bytes = rec.payload.decode_inline();
            let promoted = inline_bytes
                .as_ref()
                .is_some_and(|b| b.len() > inline_threshold);
            if let (true, Some(_), Some(bytes)) = (promoted, key.as_ref(), inline_bytes.as_ref()) {
                sealed_raws.insert(
                    raw_id.clone(),
                    SealedRaw {
                        content_hash_hex: rec.content_hash.hex.clone(),
                        json: serde_json::from_slice(bytes).ok(),
                    },
                );
            }

            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM raw_records WHERE source_id=?1 AND coordinate=?2 AND content_hash_hex=?3",
                    params![source_id, rec.coordinate.coordinate, rec.content_hash.hex],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(existing_id) = existing {
                stats.previously_seen += 1;
                // force_rescan restores the body of a record that delete-by-provenance
                // redacted, through the same blob and encryption path as a first
                // observation. Rows that were never tombstoned are left alone, and a
                // quarantined record stays quarantined.
                if force_rescan {
                    let tombstoned = tx
                        .query_row(
                            "SELECT 1 FROM raw_records
                             WHERE id=?1 AND parse_state='excluded' AND parse_reason LIKE 'tombstone%'",
                            [&existing_id],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                    if tombstoned {
                        let (payload_json, native_s) = self.stored_raw_payload(
                            &tx,
                            rec,
                            inline_bytes.as_deref(),
                            inline_threshold,
                            key.as_ref(),
                        )?;
                        let quarantined: Option<String> = tx
                            .query_row(
                                "SELECT reason FROM quarantine WHERE raw_record_id=?1",
                                [&existing_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        let (state, reason) = match quarantined {
                            Some(reason) => ("quarantined", Some(reason)),
                            None => (parse_state_str(&rec.parse_state), rec.parse_reason.clone()),
                        };
                        tx.execute(
                            "UPDATE raw_records SET payload_json=?2, native_json=?3,
                               parse_state=?4, parse_reason=?5
                             WHERE id=?1",
                            params![existing_id, payload_json, native_s, state, reason],
                        )?;
                        restored_raws += 1;
                    }
                }
                // Do not insert raw again; emissions for this raw are still in `emissions`
                // and must respect tombstones (handled below).
                continue;
            }

            // JSONL mid-file rewrite detection: a byte-coordinate that already has sealed raw
            // with DIFFERENT content is a rewrite of existing evidence (e.g. a byte flipped in
            // an already-consumed region). Quarantine it as an explicit integrity anomaly rather
            // than normalize it as a new unique execution. The original sealed raw is preserved.
            let mut rewrote: bool = false;
            if rec.coordinate.coordinate.starts_with("byte:") {
                rewrote = tx
                    .query_row(
                        "SELECT 1 FROM raw_records WHERE source_id=?1 AND coordinate=?2 AND content_hash_hex<>?3 LIMIT 1",
                        params![source_id, rec.coordinate.coordinate, rec.content_hash.hex],
                        |_| Ok(true),
                    )
                    .optional()?
                    .unwrap_or(false);
                if rewrote {
                    rewrite_quarantined_ids.insert(raw_id.clone());
                }
            }
            let effective_state = if rewrote {
                ParseState::Quarantined
            } else {
                rec.parse_state.clone()
            };
            let effective_reason = if rewrote {
                Some("jsonl_mid_file_rewrite".to_string())
            } else {
                rec.parse_reason.clone()
            };

            let (payload, native_s) = self.stored_raw_payload(
                &tx,
                rec,
                inline_bytes.as_deref(),
                inline_threshold,
                key.as_ref(),
            )?;

            tx.execute(
                "INSERT INTO raw_records(
                    id, installation_id, source_id, coordinate, content_hash_algo, content_hash_hex,
                    native_type, parse_state, parse_reason, snapshot_id, native_id, schema_fingerprint,
                    parser_version, ingest_run_id, observed_at, payload_kind, payload_json, native_json
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    raw_id,
                    rec.coordinate.installation_id,
                    rec.coordinate.source_id,
                    rec.coordinate.coordinate,
                    "sha256",
                    rec.content_hash.hex,
                    rec.native_type,
                    parse_state_str(&effective_state),
                    effective_reason,
                    rec.coordinate.snapshot_id,
                    rec.coordinate.native_id,
                    rec.coordinate.schema_fingerprint,
                    rec.coordinate.parser_version,
                    rec.coordinate.ingest_run_id,
                    rec.observed_at,
                    "payload",
                    payload,
                    native_s
                ],
            )?;
            stats.inserted += 1;
            match effective_state {
                ParseState::Complete => stats.normalized += 1,
                ParseState::Partial => stats.partial += 1,
                ParseState::Unknown => stats.unknown += 1,
                ParseState::Excluded => stats.excluded += 1,
                ParseState::Quarantined => {
                    stats.quarantined += 1;
                    tx.execute(
                        "INSERT OR REPLACE INTO quarantine(raw_record_id, reason, details_json, created_at)
                         VALUES (?1, ?2, '{}', ?3)",
                        params![
                            raw_id,
                            effective_reason.clone().unwrap_or_else(|| "quarantined".into()),
                            now_utc().to_rfc3339()
                        ],
                    )?;
                }
                ParseState::Failed => stats.failed += 1,
            }
        }

        // Preload tombstoned raw ids for this batch so emissions cannot resurrect graph.
        // force_rescan lifts tombstones (an explicit privacy override).
        let mut tombstoned_raws: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut lifted = 0usize;
        for (i, _rec) in records.iter().enumerate() {
            let raw_id = raw_ids[i].clone();
            if force_rescan {
                // Lift tombstone; payload body restored in previously_seen path above
                // when re-observed with same content hash.
                lifted += tx.execute(
                    "DELETE FROM tombstones WHERE entity_kind='raw_record' AND entity_id=?1",
                    params![raw_id],
                )?;
                continue;
            }
            if Self::tx_active_tombstone(&tx, &raw_id)? {
                tombstoned_raws.insert(raw_id);
            } else {
                // Also treat excluded raw as non-resurrectable for emissions.
                let excl: Option<String> = tx
                    .query_row(
                        "SELECT parse_state FROM raw_records WHERE id=?1",
                        params![raw_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if excl.as_deref() == Some("excluded") {
                    tombstoned_raws.insert(raw_id);
                }
            }
        }
        if lifted > 0 || restored_raws > 0 {
            // An explicit privacy override: leave an audit trail in the same commit.
            tx.execute(
                "INSERT INTO audit_log(at, action, actor, details_json, redacted)
                 VALUES (?1, 'force_rescan_lift', 'local', ?2, 1)",
                params![
                    now_utc().to_rfc3339(),
                    serde_json::json!({
                        "source_id": source_id,
                        "tombstones_lifted": lifted,
                        "raw_records_restored": restored_raws,
                    })
                    .to_string()
                ],
            )?;
        }

        for em in emissions {
            if tombstoned_raws.contains(&em.raw_record_id) {
                continue;
            }
            // A JSONL mid-file rewrite must not surface as a new unique execution.
            if rewrite_quarantined_ids.contains(&em.raw_record_id) {
                continue;
            }
            // Defense in depth: skip if DB already has an *active* tombstone for this raw.
            if !force_rescan && Self::tx_active_tombstone(&tx, &em.raw_record_id)? {
                continue;
            }
            match &em.entity {
                tv_domain::canonical::CanonicalEntity::Session(s) => {
                    let meta_s = serde_json::to_string(&s.metadata).unwrap();
                    tx.execute(
                        "INSERT INTO sessions(id, provider, native_session_id, parent_session_id,
                         started_at, ended_at, metadata_json, raw_record_id)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                         ON CONFLICT(id) DO UPDATE SET
                           provider=excluded.provider,
                           native_session_id=COALESCE(excluded.native_session_id, sessions.native_session_id),
                           parent_session_id=COALESCE(excluded.parent_session_id, sessions.parent_session_id),
                           started_at=COALESCE(excluded.started_at, sessions.started_at),
                           ended_at=COALESCE(excluded.ended_at, sessions.ended_at),
                           -- Preserve a once-established logical session id across later
                           -- observations of the same session (an in-band handoff marker may
                           -- appear on only the seed line; later lines carry plain metadata).
                           metadata_json=CASE
                             WHEN sessions.metadata_json LIKE '%\"tombstoned\":true%'
                               THEN sessions.metadata_json
                             ELSE json_patch(
                                    COALESCE(sessions.metadata_json, '{}'),
                                    excluded.metadata_json)
                           END,
                           -- Always rebind to the observation that supplied latest state;
                           -- prior raw kept via occurrences.
                           raw_record_id=excluded.raw_record_id",
                        params![
                            s.id,
                            s.provider,
                            s.native_session_id,
                            s.parent_session_id,
                            s.started_at,
                            s.ended_at,
                            meta_s,
                            em.raw_record_id
                        ],
                    )?;
                }
                tv_domain::canonical::CanonicalEntity::Event(e) => {
                    // Upsert when content changes so mutable SQLite re-ingest refreshes
                    // the searchable projection instead of serving the first version.
                    let payload_plain = serde_json::to_string(&e.payload)
                        .map_err(|err| StoreError::Invalid(err.to_string()))?;
                    let (payload_s, sealed) =
                        match (sealed_raws.get(&em.raw_record_id), key.as_ref()) {
                            (Some(sr), Some(k)) => {
                                let is_raw = sr.content_hash_hex == e.content_hash.hex
                                    && sr.json.as_ref() == Some(&e.payload);
                                let stub = if is_raw {
                                    crate::crypto::RAW_POINTER_STUB.to_string()
                                } else {
                                    let existing =
                                        crate::crypto::existing_sealed_event(&tx, &e.id)?;
                                    self.reuse_or_seal(
                                        k,
                                        &payload_plain,
                                        existing.as_deref(),
                                        |k| {
                                            crate::crypto::seal_json_text(
                                                k,
                                                &payload_plain,
                                                serde_json::Map::new(),
                                            )
                                        },
                                    )?
                                };
                                (stub, true)
                            }
                            _ => (payload_plain, false),
                        };
                    tx.execute(
                        "INSERT INTO events(id, session_id, sequence, event_type, native_type,
                         occurred_at, content_hash_algo, content_hash_hex, payload_json, parent_event_id, raw_record_id,
                         payload_sealed)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                         ON CONFLICT(id) DO UPDATE SET
                           session_id=excluded.session_id,
                           sequence=COALESCE(excluded.sequence, events.sequence),
                           event_type=excluded.event_type,
                           native_type=COALESCE(excluded.native_type, events.native_type),
                           occurred_at=COALESCE(excluded.occurred_at, events.occurred_at),
                           content_hash_algo=excluded.content_hash_algo,
                           content_hash_hex=excluded.content_hash_hex,
                           payload_json=excluded.payload_json,
                           payload_sealed=excluded.payload_sealed,
                           parent_event_id=COALESCE(excluded.parent_event_id, events.parent_event_id),
                           -- Rebind to newest observation.
                           raw_record_id=excluded.raw_record_id
                         WHERE events.content_hash_hex IS NULL
                            OR events.content_hash_hex != excluded.content_hash_hex
                            OR events.payload_json != excluded.payload_json
                            OR events.payload_sealed != excluded.payload_sealed
                            OR events.raw_record_id != excluded.raw_record_id
                            -- A re-read row fills a time an older adapter left out.
                            OR (events.occurred_at IS NULL AND excluded.occurred_at IS NOT NULL)",
                        params![
                            e.id,
                            e.session_id,
                            e.sequence,
                            e.event_type,
                            e.native_type,
                            e.occurred_at,
                            "sha256",
                            e.content_hash.hex,
                            payload_s,
                            e.parent_event_id,
                            em.raw_record_id,
                            sealed as i64
                        ],
                    )?;
                }
                tv_domain::canonical::CanonicalEntity::Edge(edge) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO edges(id, from_id, to_id, edge_type, evidence_json, raw_record_id)
                         VALUES (?1,?2,?3,?4,?5,?6)",
                        params![
                            edge.id,
                            edge.from_id,
                            edge.to_id,
                            edge.edge_type,
                            serde_json::to_string(&edge.evidence).unwrap(),
                            em.raw_record_id
                        ],
                    )?;
                }
                tv_domain::canonical::CanonicalEntity::ToolExecution(t) => {
                    // Merge call/result halves; retain both raw provenance ids in metadata
                    // so deleting either half finds the tool row.
                    let existing_meta: Option<(String, bool)> = tx
                        .query_row(
                            "SELECT metadata_json, metadata_sealed FROM tool_executions WHERE id=?1",
                            [&t.id],
                            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
                        )
                        .optional()?;
                    let existing_sealed = existing_meta
                        .as_ref()
                        .filter(|(_, sealed)| *sealed)
                        .map(|(s, _)| s.clone());
                    let mut meta = t.metadata.clone();
                    if let Some((s, sealed)) = existing_meta {
                        let old_text = if sealed { self.open_sealed(&s, "")? } else { s };
                        if let Ok(old) = serde_json::from_str::<serde_json::Value>(&old_text) {
                            meta = merge_json_objects(old, meta);
                        }
                    }
                    meta = attach_tool_raw_provenance(
                        meta,
                        &em.raw_record_id,
                        t.call_event_id.is_some(),
                        t.result_event_id.is_some(),
                    );
                    // Either half from a sealed record keeps the merged row sealed.
                    let seal_key = key.as_ref().filter(|_| {
                        sealed_raws.contains_key(&em.raw_record_id) || existing_sealed.is_some()
                    });
                    let (meta_s, meta_sealed) = match seal_key {
                        Some(k) => (
                            self.reuse_or_seal(
                                k,
                                &meta.to_string(),
                                existing_sealed.as_deref(),
                                |k| crate::crypto::seal_tool_metadata(k, &meta),
                            )?,
                            true,
                        ),
                        None => (meta.to_string(), false),
                    };
                    tx.execute(
                        "INSERT INTO tool_executions(id, session_id, call_event_id, result_event_id,
                         tool_name, status, metadata_json, raw_record_id, metadata_sealed)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
                         ON CONFLICT(id) DO UPDATE SET
                           -- Prefer session from the call half when present (pairing).
                           session_id=CASE
                             WHEN excluded.call_event_id IS NOT NULL
                                  AND TRIM(excluded.call_event_id) != ''
                               THEN excluded.session_id
                             ELSE tool_executions.session_id END,
                           call_event_id=COALESCE(excluded.call_event_id, tool_executions.call_event_id),
                           result_event_id=COALESCE(excluded.result_event_id, tool_executions.result_event_id),
                           tool_name=COALESCE(excluded.tool_name, tool_executions.tool_name),
                           status=CASE
                             WHEN excluded.status != '' AND excluded.status != 'unknown'
                               THEN excluded.status ELSE tool_executions.status END,
                           metadata_json=excluded.metadata_json,
                           metadata_sealed=excluded.metadata_sealed,
                           raw_record_id=CASE
                             WHEN tool_executions.raw_record_id IS NULL OR tool_executions.raw_record_id=''
                               THEN excluded.raw_record_id
                             ELSE tool_executions.raw_record_id END",
                        params![
                            t.id,
                            t.session_id,
                            t.call_event_id,
                            t.result_event_id,
                            t.tool_name,
                            t.status,
                            meta_s,
                            em.raw_record_id,
                            meta_sealed as i64
                        ],
                    )?;
                }
            }
            // Auto-occurrence for every event emission (physical observation of identity).
            if let tv_domain::canonical::CanonicalEntity::Event(e) = &em.entity {
                let occ_id =
                    tv_domain::ids::DeterministicId::from_parts("occ", &[&e.id, &em.raw_record_id])
                        .into_string();
                // Detect copied ancestry: same event id already has another occurrence.
                let prior: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM occurrences WHERE canonical_event_id=?1",
                        [&e.id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                tx.execute(
                    "INSERT OR IGNORE INTO occurrences(id, canonical_event_id, raw_record_id, context, is_copied_ancestry)
                     VALUES (?1,?2,?3,?4,?5)",
                    params![
                        occ_id,
                        e.id,
                        em.raw_record_id,
                        "auto_event_observation",
                        (prior > 0) as i64
                    ],
                )?;
            }
        }

        // Enforce raw-id tombstones only (provenance-scoped anti-resurrection).
        if !force_rescan {
            for (i, _rec) in records.iter().enumerate() {
                let raw_id = raw_ids[i].clone();
                if !Self::tx_active_tombstone(&tx, &raw_id)? {
                    continue;
                }
                tx.execute(
                    "UPDATE raw_records SET parse_state='excluded', parse_reason='tombstone_anti_resurrection',
                     payload_json='{\"redacted\":true}', native_json=NULL
                     WHERE id=?1",
                    params![raw_id],
                )?;
                // Hard FTS delete: an ignored error would leave deleted text
                // searchable.
                tx.execute(
                    "DELETE FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
                    params![raw_id],
                )?;
                tx.execute(
                    "DELETE FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id=?1)",
                    params![raw_id],
                )?;
                tx.execute(
                    "UPDATE events SET payload_json='{\"redacted\":true,\"tombstoned\":true}', payload_sealed=0
                     WHERE raw_record_id=?1",
                    params![raw_id],
                )?;
                // Re-strip graph objects if a race resurrected them earlier in the batch.
                tx.execute(
                    "DELETE FROM tool_executions WHERE raw_record_id=?1",
                    params![raw_id],
                )?;
                tx.execute("DELETE FROM edges WHERE raw_record_id=?1", params![raw_id])?;
                tx.execute(
                    "DELETE FROM occurrences WHERE raw_record_id=?1",
                    params![raw_id],
                )?;
            }
        }

        // Cursor advancement only with committed output
        tx.execute(
            "INSERT INTO source_cursors(source_id, position, generation, content_fingerprint, updated_at)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(source_id) DO UPDATE SET
               position=excluded.position,
               generation=excluded.generation,
               content_fingerprint=excluded.content_fingerprint,
               updated_at=excluded.updated_at",
            params![
                source_id,
                cursor_after.position,
                cursor_after.generation as i64,
                cursor_after.content_fingerprint,
                now_utc().to_rfc3339()
            ],
        )?;

        let batch_id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO ingest_batches(id, run_id, source_id, batch_index, cursor_before, cursor_after, stats_json, committed_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                batch_id,
                run_id,
                source_id,
                batch_index as i64,
                batch_cursor_json(cursor_before),
                batch_cursor_json(cursor_after),
                serde_json::to_string(&stats).unwrap(),
                now_utc().to_rfc3339()
            ],
        )?;

        // Keep an O(1) cache inside the same transaction. A kill after commit
        // still has these keys, so the next status() does not COUNT(*).
        bump_status_cache(&tx, stats.inserted, stats.quarantined)?;
        tx.commit()?;

        // Ensure a minimal observation manifest exists whenever the cursor leaves
        // start: `verify` treats an advanced cursor without one as a hard failure.
        // The pipeline replaces it with a full native-derived manifest after the
        // source finishes.
        let advanced = cursor_after.position != "0"
            && cursor_after.position != "{}"
            && !cursor_after.position.is_empty()
            && cursor_after.position != "done"
            && !cursor_after.position.starts_with("done:");
        if advanced {
            let gen = cursor_after.generation.max(1);
            let present: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM source_observation_manifests
                     WHERE source_id=?1 AND generation=?2",
                    params![source_id, gen as i64],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if present == 0 {
                let raw_count: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM raw_records WHERE source_id=?1",
                        [source_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let _ = self.record_source_observation_manifest(
                    source_id,
                    gen,
                    "provisional",
                    &serde_json::json!({
                        "kind": "provisional",
                        "generation": gen,
                        "raw_count": raw_count,
                        "provisional": true,
                        "coordinates_truncated": true,
                        "note": "auto-stub after batch commit; pipeline replaces with independent inventory; verify hard-fails while provisional"
                    }),
                );
            }
        }

        Ok(stats)
    }

    pub fn verify(&self) -> Result<VerifyReport, StoreError> {
        self.verify_with(&VerifyOptions::default())
    }

    pub fn verify_with(&self, opts: &VerifyOptions) -> Result<VerifyReport, StoreError> {
        verify::verify(self, *opts).map_err(StoreError::Invalid)
    }

    /// Persist a source-observation manifest for restore-grade accounting.
    /// The table comes from the v4 migration.
    pub fn record_source_observation_manifest(
        &self,
        source_id: &str,
        generation: u64,
        kind: &str,
        manifest: &serde_json::Value,
    ) -> Result<(), StoreError> {
        let body = manifest.to_string();
        let hash = ContentHash::sha256_bytes(body.as_bytes());
        // Stable id per (source_id, generation) so re-ingest *replaces* the prior
        // observation snapshot. Including body hash in the id created duplicate
        // rows per generation; verify then failed coordinates_hash against stale
        // manifests after append-only growth (e.g. claude history.jsonl).
        let id = tv_domain::ids::DeterministicId::from_parts(
            "som",
            &[source_id, &generation.to_string()],
        )
        .into_string();
        // Drop any legacy rows that used body-hash-qualified ids.
        self.conn.execute(
            "DELETE FROM source_observation_manifests
             WHERE source_id=?1 AND generation=?2 AND id != ?3",
            params![source_id, generation as i64, id],
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO source_observation_manifests(
               id, source_id, generation, kind, manifest_json, content_hash_hex, observed_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                id,
                source_id,
                generation as i64,
                kind,
                body,
                hash.hex,
                now_utc().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// `(payload_json, native_json)` to store for a record. A payload above
    /// `inline_threshold` is promoted to a content-addressed blob, encrypted
    /// when `key` is set; an encrypted record keeps no plaintext `native_json`.
    fn stored_raw_payload(
        &self,
        tx: &Connection,
        rec: &RawRecordEnvelope,
        inline_bytes: Option<&[u8]>,
        inline_threshold: usize,
        key: Option<&crate::keys::VaultKey>,
    ) -> Result<(String, Option<String>), StoreError> {
        fn json<T: serde::Serialize>(v: &T) -> Result<String, StoreError> {
            serde_json::to_string(v)
                .map_err(|e| StoreError::Invalid(format!("encode raw payload: {e}")))
        }
        match inline_bytes {
            Some(bytes) if bytes.len() > inline_threshold => {
                let compression =
                    crate::security::store_blob(tx, &self.root, &rec.content_hash, bytes, key)?;
                let payload = RawPayload::Blob {
                    hash: rec.content_hash.clone(),
                    size_bytes: bytes.len() as u64,
                    compression,
                };
                let native = match (key, rec.native_json.as_ref()) {
                    (None, Some(v)) => Some(json(v)?),
                    _ => None,
                };
                Ok((json(&payload)?, native))
            }
            _ => Ok((
                json(&rec.payload)?,
                rec.native_json.as_ref().map(json).transpose()?,
            )),
        }
    }

    /// Active (non-expired) raw_record tombstone within an open transaction.
    fn tx_active_tombstone(
        tx: &rusqlite::Transaction<'_>,
        raw_id: &str,
    ) -> Result<bool, StoreError> {
        let prov: Option<String> = tx
            .query_row(
                "SELECT provenance_json FROM tombstones
                 WHERE entity_kind='raw_record' AND entity_id=?1",
                params![raw_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(prov_s) = prov else {
            return Ok(false);
        };
        let prov: serde_json::Value =
            serde_json::from_str(&prov_s).unwrap_or(serde_json::json!({}));
        let expires = prov.get("expires_at").and_then(|x| x.as_str());
        Ok(crate::security::tombstone_not_expired(expires))
    }
}

/// Test-only commit failures, compiled in only with the `fault-inject`
/// feature. `TRACE_VAULT_INJECT_COMMIT_FAIL=1` fails every batch;
/// `TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER=N` fails batch N and later.
#[cfg(feature = "fault-inject")]
fn injected_commit_failure(batch_index: u32) -> Result<(), StoreError> {
    if std::env::var("TRACE_VAULT_INJECT_COMMIT_FAIL")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return Err(StoreError::Invalid(
            "injected commit failure (TRACE_VAULT_INJECT_COMMIT_FAIL)".into(),
        ));
    }
    if let Ok(n) = std::env::var("TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER") {
        if let Ok(threshold) = n.parse::<u32>() {
            if batch_index >= threshold {
                return Err(StoreError::Invalid(format!(
                    "injected commit failure after batch {threshold} (TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER)"
                )));
            }
        }
    }
    Ok(())
}

/// Where the cursor stood for one batch. The fingerprint stays on
/// `source_cursors`: copied into every batch row, it grew the never-pruned
/// `ingest_batches` table with each pass.
fn batch_cursor_json(cursor: &SourceCursor) -> String {
    serde_json::json!({
        "position": cursor.position,
        "generation": cursor.generation,
    })
    .to_string()
}

/// A blob-promoted record in the current batch while encryption is on.
struct SealedRaw {
    content_hash_hex: String,
    /// The raw bytes as JSON; an event payload equal to it is stored as a
    /// pointer to the blob instead of a second ciphertext.
    json: Option<serde_json::Value>,
}

fn source_kind_str(k: &tv_domain::source::SourceKind) -> &'static str {
    match k {
        tv_domain::source::SourceKind::JsonlFile => "jsonl_file",
        tv_domain::source::SourceKind::SqliteDb => "sqlite_db",
    }
}

fn parse_state_str(s: &ParseState) -> &'static str {
    match s {
        ParseState::Complete => "complete",
        ParseState::Partial => "partial",
        ParseState::Unknown => "unknown",
        ParseState::Excluded => "excluded",
        ParseState::Quarantined => "quarantined",
        ParseState::Failed => "failed",
    }
}

fn merge_json_objects(
    mut base: serde_json::Value,
    overlay: serde_json::Value,
) -> serde_json::Value {
    match (base.as_object_mut(), overlay.as_object()) {
        (Some(b), Some(o)) => {
            for (k, v) in o {
                b.insert(k.clone(), v.clone());
            }
            base
        }
        _ => overlay,
    }
}

/// Record call/result raw_record_ids as arrays on tool metadata for dual provenance.
fn attach_tool_raw_provenance(
    mut meta: serde_json::Value,
    raw_id: &str,
    is_call: bool,
    is_result: bool,
) -> serde_json::Value {
    if !meta.is_object() {
        meta = serde_json::json!({});
    }
    let map = meta.as_object_mut().unwrap();
    let push = |key: &str, map: &mut serde_json::Map<String, serde_json::Value>| {
        let mut arr = map
            .get(key)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let already = arr.iter().any(|x| x.as_str() == Some(raw_id));
        if !already {
            arr.push(serde_json::Value::String(raw_id.to_string()));
        }
        map.insert(key.to_string(), serde_json::Value::Array(arr));
    };
    if is_call {
        push("call_raw_record_ids", map);
    }
    if is_result {
        push("result_raw_record_ids", map);
    }
    if !is_call && !is_result {
        push("raw_record_ids", map);
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use tv_domain::hash::ContentHash;
    use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};

    #[test]
    fn init_status_empty() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        let s = v.status().unwrap();
        assert_eq!(s.raw_records, 0);
        assert_eq!(s.schema_user_version, SCHEMA_USER_VERSION);
    }

    #[test]
    fn status_meta_cache_roundtrip() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        let s1 = v.refresh_status_cache().unwrap();
        assert_eq!(s1.raw_records, 0);
        // Cached path (no exact recount) must agree after refresh.
        let s2 = v.status().unwrap();
        assert_eq!(s2.raw_records, 0);
        assert_eq!(s2.sources, s1.sources);
    }

    #[test]
    fn upsert_installation_unions_roots_and_known_roots_reports_them() {
        let vault_dir = tempdir().unwrap();
        let r1 = tempdir().unwrap();
        let r2 = tempdir().unwrap();
        let v = Vault::init(vault_dir.path()).unwrap();
        // Same stable installation id (as the pipeline uses), two root sets.
        let mut a = tv_domain::source::make_installation(vec![r1.path().to_path_buf()]);
        a.id = "install-1".into();
        v.upsert_installation(&a).unwrap();
        let mut b = tv_domain::source::make_installation(vec![r2.path().to_path_buf()]);
        b.id = "install-1".into();
        v.upsert_installation(&b).unwrap();

        let mut got = v.known_roots().unwrap();
        got.sort();
        let mut want = vec![r1.path().to_path_buf(), r2.path().to_path_buf()];
        want.sort();
        assert_eq!(got, want, "a later ingest's root must not be lost");
    }

    #[test]
    fn has_derivation_is_false_until_a_rebuild_completes() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        assert!(!v.has_derivation().unwrap());
        v.rebuild_derived().unwrap();
        assert!(v.has_derivation().unwrap());
    }

    #[test]
    fn batch_idempotent() {
        let dir = tempdir().unwrap();
        let mut v = Vault::init(dir.path()).unwrap();
        let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
        v.upsert_installation(&inst).unwrap();
        let src = SourceObject {
            id: "src1".into(),
            installation_id: inst.id.clone(),
            provider: "reference".into(),
            kind: tv_domain::source::SourceKind::JsonlFile,
            path: dir.path().join("a.jsonl"),
            portable_path: "a.jsonl".into(),
            schema_fingerprint: Some("fp1".into()),
            generation: 1,
            size_bytes: Some(10),
            mtime_ms: None,
        };
        v.upsert_source(&src).unwrap();
        let run = v.begin_run("{}").unwrap();
        let bytes = br#"{"type":"message","id":"1"}"#;
        let hash = ContentHash::sha256_bytes(bytes);
        let rec = RawRecordEnvelope {
            content_hash: hash.clone(),
            payload: RawPayload::inline_utf8(bytes),
            native_type: "message".into(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: inst.id.clone(),
                source_id: src.id.clone(),
                coordinate: "byte:0-24".into(),
                snapshot_id: None,
                native_id: Some("1".into()),
                schema_fingerprint: Some("fp1".into()),
                parser_version: "0.1.0".into(),
                ingest_run_id: run.clone(),
            },
            parse_state: ParseState::Complete,
            parse_reason: None,
            native_json: Some(serde_json::from_slice(bytes).unwrap()),
        };
        let before = SourceCursor::start();
        let after = SourceCursor {
            position: "24".into(),
            generation: 1,
            content_fingerprint: Some(hash.hex.clone()),
        };
        let s1 = v
            .commit_batch(
                &run,
                &src.id,
                0,
                &before,
                &after,
                std::slice::from_ref(&rec),
                &[],
                1024,
            )
            .unwrap();
        assert_eq!(s1.inserted, 1);
        let s2 = v
            .commit_batch(&run, &src.id, 1, &after, &after, &[rec], &[], 1024)
            .unwrap();
        assert_eq!(s2.previously_seen, 1);
        assert_eq!(s2.inserted, 0);
        let cached: String = v
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key='stats.raw_records'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(cached, "1", "batch commit must leave the count cache");
        let st = v.status().unwrap();
        assert_eq!(st.raw_records, 1);
        assert_eq!(
            st.sources, 0,
            "a batch delta must not COUNT(*) to fill sources"
        );
        assert!(st.provider_watermarks.contains_key("reference"));
    }

    /// Force-rescan restores only tombstoned rows, through the blob and
    /// encryption path, and never clears a quarantine.
    #[test]
    fn force_rescan_keeps_encryption_and_quarantine() {
        use crate::test_support::Fixture;
        let marker = "FORCE-RESCAN-MARKER-81aa";
        let mut fx = Fixture::new();
        let keydir = tempdir().unwrap();
        fx.v.enable_encryption(crate::keys::KeySource::File {
            path: keydir.path().join("k"),
        })
        .unwrap();
        let big =
            serde_json::json!({"type": "user", "content": format!("{marker} {}", "z".repeat(512))});
        let a = fx.line(&big, None);
        let orig = fx.line(&serde_json::json!({"type": "user", "n": 1}), None);
        fx.commit(&[&a, &orig], 64, false).unwrap();
        let rewrite = fx.rewrite(&orig, &serde_json::json!({"type": "user", "n": 2}));
        fx.commit(&[&rewrite], 64, false).unwrap();
        let state = |fx: &Fixture, id: &str| -> (String, Option<String>) {
            fx.v.conn()
                .query_row(
                    "SELECT parse_state, parse_reason FROM raw_records WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(state(&fx, &rewrite.raw_id).0, "quarantined");
        fx.v.delete_by_provenance(&a.raw_id, false).unwrap();

        fx.commit(&[&a, &rewrite], 64, true).unwrap();

        assert_eq!(state(&fx, &a.raw_id), ("complete".into(), None));
        assert_eq!(
            state(&fx, &rewrite.raw_id),
            ("quarantined".into(), Some("jsonl_mid_file_rewrite".into())),
            "force-rescan must not clear a quarantine"
        );
        let (payload, native): (String, Option<String>) =
            fx.v.conn()
                .query_row(
                    "SELECT payload_json, native_json FROM raw_records WHERE id=?1",
                    [&a.raw_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
        assert!(payload.contains("\"compression\":\"aes-gcm\""), "{payload}");
        assert_eq!(native, None);
        assert_eq!(fx.db_contains(marker), Vec::<String>::new());
        let lifted: i64 =
            fx.v.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_log WHERE action='force_rescan_lift'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(lifted, 1, "the override is audited");
        let opened =
            fx.v.open_sealed(crate::crypto::RAW_POINTER_STUB, &a.hash.hex)
                .unwrap();
        assert!(opened.contains(marker));
    }

    #[test]
    fn observation_manifest_replaces_same_generation() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        let sid = "src_manifest_test";
        v.record_source_observation_manifest(
            sid,
            1,
            "jsonl",
            &serde_json::json!({
                "raw_count": 1,
                "coordinates_hash": "aaa",
                "coordinates": ["byte:0-1:g1"],
            }),
        )
        .unwrap();
        v.record_source_observation_manifest(
            sid,
            1,
            "jsonl",
            &serde_json::json!({
                "raw_count": 2,
                "coordinates_hash": "bbb",
                "coordinates": ["byte:0-1:g1", "byte:1-2:g1"],
            }),
        )
        .unwrap();
        let n: i64 = v
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM source_observation_manifests
                 WHERE source_id=?1 AND generation=1",
                [sid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "must keep a single row per source+generation");
        let body: String = v
            .conn()
            .query_row(
                "SELECT manifest_json FROM source_observation_manifests
                 WHERE source_id=?1 AND generation=1",
                [sid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(body.contains("\"raw_count\":2") || body.contains("\"raw_count\": 2"));
        assert!(body.contains("bbb"));
    }

    #[test]
    fn latest_native_session_is_per_provider() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        v.conn().execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        v.conn()
            .execute_batch(
                "INSERT INTO sessions (id, provider, native_session_id, started_at, metadata_json, raw_record_id)
                 VALUES
                 ('g-old', 'grok', 'g-old', '2020-01-01T00:00:00Z', '{}', 'r1'),
                 ('p-new', 'pi', 'p-new', '2026-01-01T00:00:00Z', '{}', 'r2'),
                 ('g-new', 'grok', 'g-new', '2024-01-01T00:00:00Z', '{}', 'r3');",
            )
            .unwrap();
        assert_eq!(
            v.latest_native_session("grok").unwrap().as_deref(),
            Some("g-new")
        );
        assert_eq!(
            v.latest_native_session("pi").unwrap().as_deref(),
            Some("p-new")
        );
        assert_eq!(v.latest_native_session("codex").unwrap(), None);
    }
}
