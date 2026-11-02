use rusqlite::backup::StepResult;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tv_domain::hash::ContentHash;
use uuid::Uuid;

#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
static SNAPSHOT_CALLS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "{path}: the provider held a write lock for {secs}s, so no consistent snapshot was taken; nothing was ingested from it, and the next pass retries"
    )]
    Busy { path: String, secs: u64 },
    #[error("{0}")]
    Cursor(String),
}

/// Longest a snapshot waits for a provider's write lock to clear.
pub const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(30);

/// Create a WAL-consistent read-only snapshot using SQLite online backup API.
/// Source is opened read-only; snapshot is a separate file under `dest_dir`.
///
/// Callers must [`cleanup_snapshot`] when finished so temporary files do not
/// accumulate under the vault (audit re-P0 privacy/lifecycle).
pub fn snapshot_sqlite(source: &Path, dest_dir: &Path) -> Result<PathBuf, SnapshotError> {
    snapshot_sqlite_within(source, dest_dir, SNAPSHOT_TIMEOUT)
}

/// [`snapshot_sqlite`] with an explicit wall-clock limit.
///
/// The backup copies every page in one step, inside one read transaction. A
/// stepwise backup restarts whenever another connection writes between steps,
/// so under a busy writer it could loop forever. A single step cannot restart.
/// It can only find the source locked, which is retried until `timeout`.
pub fn snapshot_sqlite_within(
    source: &Path,
    dest_dir: &Path,
    timeout: Duration,
) -> Result<PathBuf, SnapshotError> {
    #[cfg(test)]
    SNAPSHOT_CALLS.fetch_add(1, Ordering::Relaxed);
    fs::create_dir_all(dest_dir)?;
    let dest = dest_dir.join(format!("snap-{}.sqlite3", Uuid::new_v4()));
    let copied = copy_in_one_step(source, &dest, timeout);
    if copied.is_err() {
        cleanup_snapshot(&dest);
    }
    copied.map(|()| dest)
}

fn copy_in_one_step(source: &Path, dest: &Path, timeout: Duration) -> Result<(), SnapshotError> {
    // Open source URI read-only
    let uri = tv_domain::encoding::sqlite_file_uri(source);
    let src = Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    // The loop below owns the waiting, so the deadline holds. rusqlite's
    // default 5 s busy handler would block inside each step.
    src.busy_timeout(Duration::ZERO)?;
    let mut dst = Connection::open(dest)?;
    let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(5);
    loop {
        // -1 copies every remaining page, WAL frames included.
        let step = backup.step(-1)?;
        if step == StepResult::Done {
            return Ok(());
        }
        // Busy or Locked: the provider holds a lock. Anything else means a
        // step stopped short, and the next one resumes.
        if Instant::now() >= deadline {
            return Err(SnapshotError::Busy {
                path: source.display().to_string(),
                secs: timeout.as_secs(),
            });
        }
        if matches!(step, StepResult::Busy | StepResult::Locked) {
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }
}

/// Remove a temporary snapshot and SQLite sidecars (`-wal`/`-shm`).
pub fn cleanup_snapshot(path: &Path) {
    // Windows holds locks until all handles drop; retry briefly for AV/indexers.
    let remove = |p: &Path| {
        for attempt in 0..8 {
            match fs::remove_file(p) {
                Ok(()) => return,
                Err(e) if attempt + 1 < 8 && p.exists() => {
                    let _ = e;
                    std::thread::sleep(std::time::Duration::from_millis(25 * (attempt + 1) as u64));
                }
                Err(_) => return,
            }
        }
    };
    remove(path);
    let wal = path.with_extension("sqlite3-wal");
    // path is snap-UUID.sqlite3 → also try path + "-wal"
    let wal2 = PathBuf::from(format!("{}-wal", path.display()));
    let shm2 = PathBuf::from(format!("{}-shm", path.display()));
    remove(&wal);
    remove(&wal2);
    remove(&shm2);
    let journal = PathBuf::from(format!("{}-journal", path.display()));
    remove(&journal);
}

/// Map composite HWM cursor keys to physical SQLite table names.
fn hwm_key_to_table(key: &str) -> Option<&'static str> {
    match key {
        "acp" | "acp_replay" => Some("acp_replay_events"),
        "subagent" => Some("subagent_runs"),
        "sessions" => Some("sessions"),
        "messages" => Some("messages"),
        "session" => Some("session"),
        "message" => Some("message"),
        "part" => Some("part"),
        "event" => Some("event"),
        "session_v2" => Some("session_v2"),
        "session_message" => Some("session_message"),
        // Unknown cursor keys (e.g. non-table markers) map to no physical table.
        _ => None,
    }
}

/// How many times [`snapshot_sqlite`] has been entered in this process.
#[cfg(test)]
pub fn snapshot_calls() -> u64 {
    SNAPSHOT_CALLS.load(Ordering::Relaxed)
}

/// Reset the [`snapshot_sqlite`] counter. Tests that share a process must
/// call this before they assert a count.
#[cfg(test)]
pub fn reset_snapshot_calls() {
    SNAPSHOT_CALLS.store(0, Ordering::Relaxed);
}

/// Live SQLite identity, including the `-wal` sidecar.
///
/// The main-file fingerprint is the JSONL v2 form. `|wal:0` means the sidecar
/// is absent or empty: opening a WAL database creates a zero-length `-wal`
/// that holds no frames. A sidecar with bytes is `|wal:{size}:{mtime_ns}`.
/// Comparing the main file alone would treat WAL-only history as unchanged.
pub fn sqlite_store_fingerprint(path: &Path) -> Result<String, SnapshotError> {
    let main = crate::jsonl::file_fingerprint(path)
        .map_err(|err| SnapshotError::Io(std::io::Error::other(err.to_string())))?;
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let wal_part = match fs::metadata(&wal) {
        Ok(meta) if meta.len() == 0 => "wal:0".to_string(),
        Ok(meta) => {
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            format!("wal:{}:{mtime_ns}", meta.len())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => "wal:0".to_string(),
        Err(err) => return Err(err.into()),
    };
    Ok(format!("{main}|{wal_part}"))
}

/// Compose file fingerprint + optional row-content sample for cursor storage.
pub fn compose_content_fingerprint(file_fp: &str, row_sample: &str) -> String {
    if row_sample.is_empty() {
        file_fp.to_string()
    } else {
        format!("{file_fp}#rs:{row_sample}")
    }
}

pub fn compose_fp_full(
    file_fp: &str,
    row_sample: &str,
    cursor_boundary: &str,
    session_ctx: &str,
) -> String {
    let mut s = compose_content_fingerprint(file_fp, row_sample);
    if !cursor_boundary.is_empty() {
        s.push_str("#cb:");
        s.push_str(cursor_boundary);
    }
    if !session_ctx.is_empty() {
        s.push_str("#sess:");
        s.push_str(session_ctx);
    }
    s
}

/// Split a stored content fingerprint into file part and optional row sample.
/// File part is everything before the first `#` tag.
pub fn split_content_fingerprint(fp: &str) -> (&str, Option<String>) {
    let file = fp.split('#').next().unwrap_or(fp);
    let rs = extract_tag(fp, "rs");
    (file, rs)
}

/// Extract a `#tag:value` segment (value ends at next `#` or EOS).
pub fn extract_tag(fp: &str, tag: &str) -> Option<String> {
    let needle = format!("#{tag}:");
    let rest = fp.split_once(&needle)?.1;
    let val = rest.split('#').next().unwrap_or(rest);
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Remove crash-left temporary snapshots older than a few minutes.
pub fn scavenge_stale_snapshots(snap_dir: &Path) {
    let Ok(rd) = fs::read_dir(snap_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for ent in rd.flatten() {
        let path = ent.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        // `.jsonl` is a decoded dsh snapshot. Leaving it would keep plaintext.
        let snapshot =
            name.starts_with("snap-") && (name.ends_with(".sqlite3") || name.ends_with(".jsonl"));
        if !snapshot {
            continue;
        }
        let stale = ent
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 300)
            .unwrap_or(false);
        if stale {
            cleanup_snapshot(&path);
        }
    }
}

/// How many trailing rowids (including HWM) to content-sample per table.
/// Used only for *legacy* sample-format comparison; integrity path uses full commits.
pub const HWM_SAMPLE_WINDOW: i64 = 256;
/// Cap for storing explicit native rowid lists in the observation manifest body.
/// Above this, only the cryptographic set commitment is stored.
pub const NATIVE_ROWID_LIST_MAX: i64 = 100_000;

/// Double-quote a SQLite identifier. An embedded quote is escaped by doubling
/// it, so a name taken from `sqlite_master` cannot close the identifier.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Full SHA-256 hex of type-tagged row content (audit re-P0-2: not a 16-char prefix).
fn hash_sqlite_row(conn: &Connection, table: &str, rowid: i64) -> Option<String> {
    let sql = format!("SELECT * FROM {} WHERE rowid=?1", quote_ident(table));
    let mut stmt = conn.prepare(&sql).ok()?;
    let col_count = stmt.column_count();
    let row = stmt
        .query_row([rowid], |r| {
            let mut cells = Vec::with_capacity(col_count);
            for i in 0..col_count {
                // Type-tagged cells so integer 1 ≠ text "1" ≠ NULL (audit re-P0-1).
                let cell = if let Ok(n) = r.get_ref(i) {
                    match n {
                        rusqlite::types::ValueRef::Null => "N:".to_string(),
                        rusqlite::types::ValueRef::Integer(v) => format!("I:{v}"),
                        rusqlite::types::ValueRef::Real(v) => format!("F:{v}"),
                        rusqlite::types::ValueRef::Text(t) => {
                            format!("T:{}", String::from_utf8_lossy(t))
                        }
                        rusqlite::types::ValueRef::Blob(b) => {
                            format!("B:{}", ContentHash::sha256_bytes(b).hex)
                        }
                    }
                } else {
                    "N:".into()
                };
                cells.push(cell);
            }
            Ok(cells.join("\x1f"))
        })
        .ok()?;
    Some(ContentHash::sha256_bytes(row.as_bytes()).hex)
}

/// Row sample string for cross-run mutation compare.
/// Format (v2 multi-row): `key@rid:hash16;key@rid2:hash16;…` (sorted).
/// Legacy v1 `key=hwm:hash` is still parsed by [`hwm_sample_mutated`].
pub fn sqlite_hwm_content_parts(path: &Path, position: &str) -> Result<String, SnapshotError> {
    if position.is_empty() || position == "0" || position == "{}" {
        return Ok(String::new());
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(position) else {
        return Ok(String::new());
    };
    let Some(map) = v.as_object() else {
        return Ok(String::new());
    };
    let uri = tv_domain::encoding::sqlite_file_uri(path);
    let conn = Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    let mut parts: Vec<String> = Vec::new();
    for (key, val) in map {
        if key.contains('#') {
            continue;
        }
        let hwm = val.as_i64().unwrap_or(0);
        if hwm <= 0 {
            continue;
        }
        let Some(table) = hwm_key_to_table(key) else {
            continue;
        };
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if exists == 0 {
            continue;
        }
        // Integrity: hash **every** native row actually present at or below HWM
        // (audit re-P0-2). Sparse deletes appear as absence; no stride sampling.
        let sql = format!(
            "SELECT rowid FROM {} WHERE rowid >= 1 AND rowid <= ?1 ORDER BY rowid",
            quote_ident(table)
        );
        let mut stmt = conn.prepare(&sql)?;
        let rids: Vec<i64> = stmt
            .query_map([hwm], |r| r.get(0))?
            .filter_map(|x| x.ok())
            .collect();
        for rid in rids {
            if let Some(h) = hash_sqlite_row(&conn, table, rid) {
                parts.push(format!("{key}@{rid}:{h}"));
            }
        }
    }
    parts.sort();
    Ok(parts.join(";"))
}

/// True when previously observed row content no longer matches.
/// Compares overlapping `key@rid` samples; advances of HWM alone are not mutation.
pub fn hwm_sample_mutated(prev_parts: &str, new_parts: &str) -> bool {
    if prev_parts.is_empty() {
        return false;
    }
    if new_parts.is_empty() {
        return true;
    }
    // Parse v2 `key@rid:hash` and legacy v1 `key=hwm:hash`.
    let parse = |s: &str| -> std::collections::BTreeMap<(String, i64), String> {
        let mut m = std::collections::BTreeMap::new();
        for part in s.split(';') {
            if let Some((left, hash)) = part.split_once(':') {
                if let Some((key, rid_s)) = left.split_once('@') {
                    if let Ok(rid) = rid_s.parse::<i64>() {
                        m.insert((key.to_string(), rid), hash.to_string());
                        continue;
                    }
                }
                // legacy key=hwm:hash
                if let Some((key, hwm_s)) = left.split_once('=') {
                    if let Ok(hwm) = hwm_s.parse::<i64>() {
                        m.insert((key.to_string(), hwm), hash.to_string());
                    }
                }
            }
        }
        m
    };
    let prev = parse(prev_parts);
    let new = parse(new_parts);
    // Max rid sampled per key in new (acts as HWM proxy).
    let mut new_max: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for (k, rid) in new.keys() {
        let e = new_max.entry(k.clone()).or_insert(0);
        if *rid > *e {
            *e = *rid;
        }
    }
    for ((key, rid), prev_hash) in &prev {
        if let Some(new_hash) = new.get(&(key.clone(), *rid)) {
            if new_hash != prev_hash {
                return true;
            }
            continue;
        }
        // Missing from new sample.
        match new_max.get(key) {
            None => return true,                   // table key gone
            Some(&nh) if nh < *rid => return true, // cursor went backwards past this rid
            Some(&nh) => {
                // Missing while still in the sampled regions (first 8 + trailing window).
                let in_first = *rid <= 8 && *rid <= nh;
                let window_start = (nh - HWM_SAMPLE_WINDOW + 1).max(1);
                let in_trail = *rid >= window_start && *rid <= nh;
                if in_first || in_trail {
                    return true;
                }
            }
        }
        let _ = prev_hash;
    }
    false
}

/// Independent native snapshot inventory (audit re-P0-1).
/// Enumerates **all** user tables — not only adapter cursor keys.
pub fn sqlite_independent_source_inventory(
    path: &Path,
) -> Result<serde_json::Value, SnapshotError> {
    let uri = tv_domain::encoding::sqlite_file_uri(path);
    let conn = Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    let table_names: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.filter_map(|x| x.ok()).collect()
    };
    let mut tables = serde_json::Map::new();
    let mut total: i64 = 0;
    let mut commit_parts: Vec<String> = Vec::new();
    let mut rid_parts: Vec<String> = Vec::new();
    for table in &table_names {
        let max_rid: i64 = conn
            .query_row(
                &format!("SELECT COALESCE(MAX(rowid), 0) FROM {}", quote_ident(table)),
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let count: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {}", quote_ident(table)),
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut stmt = conn.prepare(&format!(
            "SELECT rowid FROM {} ORDER BY rowid",
            quote_ident(table)
        ))?;
        let ids: Vec<i64> = stmt
            .query_map([], |r| r.get(0))?
            .filter_map(|x| x.ok())
            .collect();
        total += ids.len() as i64;
        for id in &ids {
            rid_parts.push(format!("{table}:{id}"));
            if let Some(h) = hash_sqlite_row(&conn, table, *id) {
                commit_parts.push(format!("{table}@{id}:{h}"));
            }
        }
        let inline = ids.len() as i64 <= NATIVE_ROWID_LIST_MAX;
        tables.insert(
            table.clone(),
            serde_json::json!({
                "native_max_rowid": max_rid,
                "native_count": count,
                "rowids": if inline { serde_json::json!(ids) } else { serde_json::Value::Null },
                "rowids_inline": inline,
            }),
        );
    }
    commit_parts.sort();
    rid_parts.sort();
    Ok(serde_json::json!({
        "kind": "sqlite_independent_inventory",
        "schema": 2,
        "tables": tables,
        "table_names": table_names,
        "content_set_hash": ContentHash::sha256_bytes(commit_parts.join("\n").as_bytes()).hex,
        "rowids_hash": ContentHash::sha256_bytes(rid_parts.join("\n").as_bytes()).hex,
        "total_native_rowids": total,
        "independent_of_adapter_cursor": true,
    }))
}

/// Build a structured observation manifest for a SQLite snapshot + cursor.
/// Inventory is independent of the adapter cursor (audit re-P0-1).
pub fn sqlite_observation_manifest(
    path: &Path,
    position: &str,
    generation: u64,
) -> Result<serde_json::Value, SnapshotError> {
    let parts = sqlite_hwm_content_parts(path, position)?;
    let inventory = sqlite_independent_source_inventory(path)?;
    let file_fp = crate::jsonl::file_fingerprint(path).unwrap_or_default();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(position) else {
        return Ok(serde_json::json!({
            "kind": "sqlite",
            "generation": generation,
            "position": position,
            "provisional": false,
            "independent_inventory": inventory,
            "row_sample": parts,
            "sample_format": "key@rid:sha256",
            "snapshot_file_fp": file_fp,
        }));
    };
    let mut cursor_tables = serde_json::Map::new();
    if let Some(map) = v.as_object() {
        for (key, val) in map {
            if key.contains('#') {
                continue;
            }
            let hwm = val.as_i64().unwrap_or(0);
            cursor_tables.insert(
                key.clone(),
                serde_json::json!({
                    "adapter_hwm": hwm,
                }),
            );
        }
    }
    Ok(serde_json::json!({
        "kind": "sqlite",
        "generation": generation,
        "position": position,
        "provisional": false,
        "adapter_cursor_tables": cursor_tables,
        "independent_inventory": inventory,
        "row_sample": parts,
        "sample_format": "key@rid:sha256",
        "snapshot_file_fp": file_fp,
        "native_rowids_schema": "v2_independent",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn scavenge_removes_old_decoded_jsonl() {
        let dir = tempdir().unwrap();
        let old = dir.path().join("snap-old.jsonl");
        let fresh = dir.path().join("snap-fresh.jsonl");
        let other = dir.path().join("notes.jsonl");
        std::fs::write(&old, b"plain").unwrap();
        std::fs::write(&fresh, b"plain").unwrap();
        std::fs::write(&other, b"plain").unwrap();
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();
        scavenge_stale_snapshots(dir.path());
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(other.exists());
    }

    #[test]
    fn backup_snapshot() {
        let dir = tempdir().unwrap();
        let src_path = dir.path().join("live.sqlite3");
        {
            let c = Connection::open(&src_path).unwrap();
            c.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1),(2);")
                .unwrap();
        }
        let snap = snapshot_sqlite(&src_path, dir.path()).unwrap();
        {
            let c = Connection::open(&snap).unwrap();
            let n: i64 = c
                .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 2);
        }
        // mutate source; snapshot unchanged
        {
            let c = Connection::open(&src_path).unwrap();
            c.execute("INSERT INTO t VALUES (3)", []).unwrap();
        }
        {
            let c = Connection::open(&snap).unwrap();
            let n: i64 = c
                .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 2);
        }
        // Drop all connections before unlink (required on Windows).
        assert!(snap.exists());
        cleanup_snapshot(&snap);
        assert!(
            !snap.exists(),
            "snapshot file must be removed after cleanup"
        );
    }

    #[test]
    fn snapshot_under_an_exclusive_writer_times_out_cleanly() {
        let dir = tempdir().unwrap();
        let src_path = dir.path().join("busy.sqlite3");
        let snaps = dir.path().join("snaps");
        let writer = Connection::open(&src_path).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=DELETE;
                 CREATE TABLE t(x); INSERT INTO t VALUES (1);
                 BEGIN EXCLUSIVE; INSERT INTO t VALUES (2);",
            )
            .unwrap();
        let err = snapshot_sqlite_within(&src_path, &snaps, Duration::from_millis(50))
            .expect_err("an exclusive lock must not be copied");
        assert!(matches!(err, SnapshotError::Busy { .. }), "{err}");
        assert!(err.to_string().contains("next pass retries"), "{err}");
        let left: Vec<_> = fs::read_dir(&snaps).unwrap().collect();
        assert!(left.is_empty(), "a failed snapshot left {left:?}");

        writer.execute_batch("COMMIT;").unwrap();
        let snap = snapshot_sqlite_within(&src_path, &snaps, Duration::from_millis(50)).unwrap();
        let n: i64 = Connection::open(&snap)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        cleanup_snapshot(&snap);
    }

    #[test]
    fn snapshot_completes_while_a_wal_writer_is_mid_transaction() {
        let dir = tempdir().unwrap();
        let src_path = dir.path().join("wal.sqlite3");
        let writer = Connection::open(&src_path).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE t(x); INSERT INTO t VALUES (1);
                 BEGIN IMMEDIATE; INSERT INTO t VALUES (2);",
            )
            .unwrap();
        let snap = snapshot_sqlite_within(&src_path, dir.path(), Duration::from_secs(5)).unwrap();
        let n: i64 = Connection::open(&snap)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "an uncommitted row must not reach the snapshot");
        writer.execute_batch("COMMIT;").unwrap();
        cleanup_snapshot(&snap);
    }

    #[test]
    fn hwm_content_sample_changes_on_row_update() {
        let dir = tempdir().unwrap();
        let src_path = dir.path().join("msg.sqlite3");
        {
            let c = Connection::open(&src_path).unwrap();
            c.execute_batch(
                "CREATE TABLE message(id TEXT, data TEXT);
                 INSERT INTO message(id, data) VALUES ('a','hello');",
            )
            .unwrap();
        }
        let pos = r#"{"message":1}"#;
        let s1 = sqlite_hwm_content_parts(&src_path, pos).unwrap();
        assert!(!s1.is_empty());
        {
            let c = Connection::open(&src_path).unwrap();
            c.execute("UPDATE message SET data='goodbye' WHERE rowid=1", [])
                .unwrap();
        }
        let s2 = sqlite_hwm_content_parts(&src_path, pos).unwrap();
        assert_ne!(s1, s2, "in-place update must change sample");
        assert!(hwm_sample_mutated(&s1, &s2));
        assert!(!hwm_sample_mutated(&s1, &s1));
        let composed = compose_content_fingerprint("filefp", &s1);
        let (f, rs) = split_content_fingerprint(&composed);
        assert_eq!(f, "filefp");
        assert_eq!(rs.as_deref(), Some(s1.as_str()));
    }

    #[test]
    fn inventory_quotes_a_table_name_that_contains_a_quote() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("odd.sqlite3");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE \"a\"\"b\" (x); INSERT INTO \"a\"\"b\" (x) VALUES (1);")
                .unwrap();
        }
        let inv = sqlite_independent_source_inventory(&path).unwrap();
        let tables = inv.get("tables").and_then(|t| t.as_object()).unwrap();
        assert!(tables.contains_key("a\"b"), "{inv}");
    }
}
