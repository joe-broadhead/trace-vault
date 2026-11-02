//! Schema migrations. A vault newer than this build fails closed.

use crate::schema::{
    MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4, MIGRATION_V5, MIGRATION_V6,
    MIGRATION_V7, MIGRATION_V8,
};
use rusqlite::Connection;
use tv_domain::{CONTRACT_VERSION, SCHEMA_USER_VERSION};

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("unsupported newer schema user_version={found} (this build supports {supported})")]
    NewerSchema { found: i32, supported: i32 },
    #[error("migration interrupted: {0}")]
    Interrupted(String),
}

/// Bring a vault database up to [`SCHEMA_USER_VERSION`], one migration at a
/// time. A database newer than this build is refused untouched.
pub fn migrate(conn: &Connection) -> Result<(), MigrateError> {
    // Read user_version BEFORE any mutating pragma: journal_mode=WAL can
    // create sidecars and rewrite the header of a vault this build must refuse.
    let user_version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if user_version > SCHEMA_USER_VERSION {
        return Err(MigrateError::NewerSchema {
            found: user_version,
            supported: SCHEMA_USER_VERSION,
        });
    }

    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA trusted_schema = OFF;",
    )?;

    for (migration, ver) in [
        (MIGRATION_V1, 1),
        (MIGRATION_V2, 2),
        (MIGRATION_V3, 3),
        (MIGRATION_V4, 4),
        (MIGRATION_V5, 5),
        (MIGRATION_V6, 6),
        (MIGRATION_V7, 7),
        (MIGRATION_V8, 8),
    ] {
        let user_version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version >= ver {
            continue;
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(migration)?;
        tx.execute_batch(&format!("PRAGMA user_version = {ver};"))?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            rusqlite::params!["contract_version", CONTRACT_VERSION],
        )?;
        if ver >= 2 {
            let ver_str = ver.to_string();
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                rusqlite::params!["schema_user_version", ver_str],
            )?;
        }
        tx.commit()?;
    }

    let fk: Vec<()> = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
        let rows = stmt.query_map([], |_| Ok(()))?;
        rows.filter_map(|x| x.ok()).collect()
    };
    if !fk.is_empty() {
        return Err(MigrateError::Interrupted(format!(
            "foreign key violations: {}",
            fk.len()
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn fresh_migrates_to_current() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        let v: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_USER_VERSION);
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='turns'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let fts: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='search_fts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts, 1);
    }

    #[test]
    fn v1_upgrades_to_current() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATION_V1).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        migrate(&conn).unwrap();
        let v: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_USER_VERSION);
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='tombstones'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let manifests: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='source_observation_manifests'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(manifests, 1);
    }

    const DROPPED: [&str; 4] = [
        "snapshots",
        "process_locks",
        "path_allowlist",
        "schema_observations",
    ];

    fn has_table(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            == 1
    }

    #[test]
    fn fresh_vault_has_no_dead_tables() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        for table in DROPPED {
            assert!(!has_table(&conn, table), "{table} still exists");
        }
        assert!(has_table(&conn, "source_objects"));
    }

    #[test]
    fn upgrade_drops_dead_tables_that_hold_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for migration in [
            MIGRATION_V1,
            MIGRATION_V2,
            MIGRATION_V3,
            MIGRATION_V4,
            MIGRATION_V5,
        ] {
            conn.execute_batch(migration).unwrap();
        }
        conn.execute_batch(
            "PRAGMA user_version = 5;
             INSERT INTO installations(id, fingerprint, roots_json, created_at)
               VALUES ('i1', 'fp', '[]', '2026-01-01T00:00:00Z');
             INSERT INTO source_objects(id, installation_id, provider, kind, path, portable_path, generation)
               VALUES ('s1', 'i1', 'pi', 'jsonl_file', '/x', '~/x', 1);
             INSERT INTO schema_observations(id, source_id, fingerprint, provider, details_json, observed_at)
               VALUES ('o1', 's1', 'fp', 'pi', '{}', '2026-01-01T00:00:00Z');
             INSERT INTO snapshots(id, source_id, kind, path, created_at)
               VALUES ('n1', 's1', 'sqlite', '/snap', '2026-01-01T00:00:00Z');
             INSERT INTO process_locks(name, holder, acquired_at)
               VALUES ('vault', 'pid', '2026-01-01T00:00:00Z');
             INSERT INTO path_allowlist(path_prefix, created_at)
               VALUES ('/x', '2026-01-01T00:00:00Z');",
        )
        .unwrap();

        migrate(&conn).unwrap();

        let v: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_USER_VERSION);
        for table in DROPPED {
            assert!(!has_table(&conn, table), "{table} still exists");
        }
        let sources: i64 = conn
            .query_row("SELECT COUNT(*) FROM source_objects", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sources, 1, "the parent rows stay");
    }

    #[test]
    fn rejects_newer() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("PRAGMA user_version = 99;").unwrap();
        let err = migrate(&conn).unwrap_err();
        assert!(matches!(err, MigrateError::NewerSchema { .. }));
    }
}
