use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// Create a WAL-consistent read-only snapshot using SQLite online backup API.
/// Source is opened read-only; snapshot is a separate file under `dest_dir`.
pub fn snapshot_sqlite(source: &Path, dest_dir: &Path) -> Result<PathBuf, SnapshotError> {
    fs::create_dir_all(dest_dir)?;
    let dest = dest_dir.join(format!("snap-{}.sqlite3", Uuid::new_v4()));

    // Open source URI read-only
    let uri = format!("file:{}?mode=ro", path_as_uri(source));
    let src = Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    let mut dst = Connection::open(&dest)?;
    {
        let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
        backup.run_to_completion(100, std::time::Duration::from_millis(1), None)?;
    }
    // Ensure WAL state is folded into the snapshot file via backup API.
    Ok(dest)
}

fn path_as_uri(path: &Path) -> String {
    let s = path.display().to_string();
    // crude escape for spaces
    s.replace(' ', "%20")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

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
        let c = Connection::open(&snap).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        // mutate source; snapshot unchanged
        {
            let c = Connection::open(&src_path).unwrap();
            c.execute("INSERT INTO t VALUES (3)", []).unwrap();
        }
        let c = Connection::open(&snap).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }
}
