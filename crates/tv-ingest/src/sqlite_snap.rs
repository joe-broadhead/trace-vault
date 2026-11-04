//! Read-only snapshots of a provider's SQLite database, so ingest never reads
//! the live file, and the inventory that `verify` checks against.

use rusqlite::backup::StepResult;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tv_domain::hash::ContentHash;
use uuid::Uuid;

#[cfg(test)]
thread_local! {
    /// Per test thread, so tests that snapshot in parallel do not disturb a
    /// count another test asserts.
    static SNAPSHOT_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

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
/// Callers must [`cleanup_snapshot`] when finished: a snapshot is a plaintext
/// copy of the agent's database, and must not accumulate under the vault.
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
    SNAPSHOT_CALLS.with(|n| n.set(n.get() + 1));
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

/// One table behind a composite SQLite cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorTable {
    /// The adapter's cursor key.
    pub key: String,
    /// The physical table that key reads.
    pub table: &'static str,
    /// Highest rowid of the table already observed.
    pub hwm: i64,
}

impl CursorTable {
    /// Table prefix of this key's raw coordinates (`acp_replay:rowid:N:gG`).
    pub fn coordinate_prefix(&self) -> &str {
        match self.key.as_str() {
            "acp" => "acp_replay",
            key => key,
        }
    }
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
        "conversations" => Some("conversations"),
        "entries" => Some("entries"),
        _ => None,
    }
}

/// The tables behind a composite JSON cursor. A bare position (the reference
/// adapter's single rowid) has none. A key with no table is an error rather
/// than a skip: change detection could not see that table, so its in-place
/// updates would be dropped without a trace.
pub fn cursor_tables(position: &str) -> Result<Vec<CursorTable>, SnapshotError> {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(position) else {
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    for (key, val) in map {
        // Legacy `#` marker keys were never tables.
        if key.contains('#') {
            continue;
        }
        let Some(table) = hwm_key_to_table(&key) else {
            return Err(SnapshotError::Cursor(format!(
                "SQLite cursor key `{key}` names no table this build tracks, so in-place updates to it would be missed; the source stays at its committed cursor. Upgrade trace-vault or report this adapter bug"
            )));
        };
        out.push(CursorTable {
            key,
            table,
            hwm: val.as_i64().unwrap_or(0).max(0),
        });
    }
    Ok(out)
}

/// How many times [`snapshot_sqlite`] has been entered on this thread.
#[cfg(test)]
pub fn snapshot_calls() -> u64 {
    SNAPSHOT_CALLS.with(|n| n.get())
}

/// Reset this thread's [`snapshot_sqlite`] counter.
#[cfg(test)]
pub fn reset_snapshot_calls() {
    SNAPSHOT_CALLS.with(|n| n.set(0));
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

/// True when a SQLite store's main file was replaced or shrank. Only then do
/// its rowids stop naming the rows already observed, so only then does the
/// source start a new generation. A rewrite in place is not a replacement:
/// row versions find what changed. The head bytes are no signal either,
/// because the SQLite header holds a change counter that moves on every write.
///
/// Both fingerprints are main-file identities without the `|wal:` part.
pub fn sqlite_file_replaced(prev: &str, new: &str) -> bool {
    let size = |fp: &str| -> u64 {
        fp.split(':')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    };
    let (prev_size, new_size) = (size(prev), size(new));
    let (prev_id, new_id) = (
        crate::jsonl::fingerprint_identity(prev),
        crate::jsonl::fingerprint_identity(new),
    );
    let other_file = matches!((prev_id, new_id), (Some(a), Some(b)) if a != b);
    other_file || new_size < prev_size
}

/// Cursor fingerprint: the file part, then optional `#cb:` (JSONL consumed
/// prefix) and `#sess:` (JSONL session context) tags.
pub fn compose_fp_full(file_fp: &str, cursor_boundary: &str, session_ctx: &str) -> String {
    let mut s = file_fp.to_string();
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

/// The file part of a stored cursor fingerprint: everything before the first
/// `#` tag. Older SQLite cursors also carry a `#rs:` row sample, which is
/// ignored; row versions now live in `source_row_versions`.
pub fn fingerprint_file_part(fp: &str) -> &str {
    fp.split('#').next().unwrap_or(fp)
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

/// Cap for storing explicit native rowid lists in the observation manifest body.
/// Above this, only the rowid set hash is stored.
const NATIVE_ROWID_LIST_MAX: i64 = 100_000;

/// Double-quote a SQLite identifier. An embedded quote is escaped by doubling
/// it, so a name taken from `sqlite_master` cannot close the identifier.
pub(crate) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Native snapshot inventory, independent of the adapter: enumerates **all**
/// user tables, not only adapter cursor keys, so `verify` can account for rows
/// an adapter never read.
fn sqlite_independent_source_inventory(path: &Path) -> Result<serde_json::Value, SnapshotError> {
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
    let mut rid_parts: Vec<String> = Vec::new();
    for table in &table_names {
        // A WITHOUT ROWID table (e.g. an FTS5 shadow table) has no rowid to
        // account for. It is listed, not allowed to fail the whole inventory.
        let Ok(mut stmt) = conn.prepare(&format!(
            "SELECT rowid FROM {} ORDER BY rowid",
            quote_ident(table)
        )) else {
            tables.insert(
                table.clone(),
                serde_json::json!({ "rowids": null, "rowid_table": false }),
            );
            continue;
        };
        let ids: Vec<i64> = stmt
            .query_map([], |r| r.get(0))?
            .filter_map(|x| x.ok())
            .collect();
        let max_rid = ids.last().copied().unwrap_or(0);
        let count = ids.len() as i64;
        total += count;
        for id in &ids {
            rid_parts.push(format!("{table}:{id}"));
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
    rid_parts.sort();
    // Row content is not hashed here: row versions are tracked per row in
    // `source_row_versions`, and re-hashing every row of every table on each
    // pass made the manifest the most expensive step of a refresh.
    Ok(serde_json::json!({
        "kind": "sqlite_independent_inventory",
        "schema": 3,
        "tables": tables,
        "table_names": table_names,
        "rowids_hash": ContentHash::sha256_bytes(rid_parts.join("\n").as_bytes()).hex,
        "total_native_rowids": total,
        "independent_of_adapter_cursor": true,
    }))
}

/// Build a structured observation manifest for a SQLite snapshot + cursor.
/// The inventory is taken independently of the adapter cursor, so a cursor
/// bug cannot vouch for itself.
pub fn sqlite_observation_manifest(
    path: &Path,
    position: &str,
    generation: u64,
) -> Result<serde_json::Value, SnapshotError> {
    let inventory = sqlite_independent_source_inventory(path)?;
    let file_fp = crate::jsonl::file_fingerprint(path).unwrap_or_default();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(position) else {
        return Ok(serde_json::json!({
            "kind": "sqlite",
            "generation": generation,
            "position": position,
            "provisional": false,
            "independent_inventory": inventory,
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
    fn cursor_tables_maps_every_key_and_refuses_an_unknown_one() {
        let tables = cursor_tables(r#"{"conversations":3,"entries":9,"x#legacy":1}"#).unwrap();
        assert_eq!(
            tables.iter().map(|t| (t.table, t.hwm)).collect::<Vec<_>>(),
            [("conversations", 3), ("entries", 9)]
        );
        assert!(cursor_tables("42").unwrap().is_empty());
        let err = cursor_tables(r#"{"session":1,"widgets":4}"#).unwrap_err();
        assert!(err.to_string().contains("`widgets`"), "{err}");
    }

    #[test]
    fn only_a_new_file_or_a_shrink_replaces_a_sqlite_store() {
        let fp = |size: u64, ino: u64, head: &str| format!("{size}:9:1:{ino}:{head}:tail");
        // Growth or a rewrite in place, with the header change counter moved.
        assert!(!sqlite_file_replaced(
            &fp(4096, 7, "h1"),
            &fp(8192, 7, "h2")
        ));
        assert!(!sqlite_file_replaced(
            &fp(4096, 7, "h1"),
            &fp(4096, 7, "h2")
        ));
        assert!(sqlite_file_replaced(&fp(4096, 7, "h1"), &fp(8192, 8, "h1")));
        assert!(sqlite_file_replaced(&fp(8192, 7, "h1"), &fp(4096, 7, "h1")));
        // A v1 fingerprint has no identity; only a shrink counts.
        assert!(!sqlite_file_replaced("4096:9:h1", &fp(8192, 8, "h2")));
        // Neither has `0:0`, written where no file identity was read.
        assert!(!sqlite_file_replaced(
            "4096:9:0:0:h1:tail",
            &fp(8192, 8, "h2")
        ));
        assert!(sqlite_file_replaced(
            "8192:9:0:0:h1:tail",
            &fp(4096, 8, "h1")
        ));
    }

    /// A store renamed over the live path is another file on every platform:
    /// Unix sees a new inode, Windows a new file index.
    #[test]
    fn a_store_renamed_over_the_path_has_another_identity() {
        let dir = tempdir().unwrap();
        let live = dir.path().join("state.db");
        let other = dir.path().join("other.db");
        std::fs::write(&live, b"first").unwrap();
        std::fs::write(&other, b"second").unwrap();
        let before = crate::jsonl::file_fingerprint(&live).unwrap();
        assert!(
            crate::jsonl::fingerprint_identity(&before).is_some(),
            "{before}"
        );
        std::fs::rename(&other, &live).unwrap();
        let after = crate::jsonl::file_fingerprint(&live).unwrap();
        assert!(sqlite_file_replaced(&before, &after), "{before} -> {after}");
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
        assert!(inv.get("content_set_hash").is_none(), "{inv}");
    }

    #[test]
    fn inventory_lists_a_without_rowid_table_instead_of_failing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fts.sqlite3");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE kv (k PRIMARY KEY, v) WITHOUT ROWID; INSERT INTO kv VALUES (1, 2);
                 CREATE TABLE t (x); INSERT INTO t VALUES (1), (2);",
            )
            .unwrap();
        let inv = sqlite_independent_source_inventory(&path).unwrap();
        assert_eq!(inv["tables"]["kv"]["rowid_table"], false, "{inv}");
        assert_eq!(inv["tables"]["t"]["native_count"], 2, "{inv}");
        assert_eq!(inv["total_native_rowids"], 2, "{inv}");
    }
}
