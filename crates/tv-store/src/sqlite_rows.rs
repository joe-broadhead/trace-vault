//! Per-row change versions for SQLite sources.
//!
//! A provider updates SQLite rows in place. Ingest keeps one version per native
//! row it has observed, so a later pass re-reads only the rows whose version
//! moved and records each as a new observation of the same coordinate. A
//! version is written only after the observation it describes is committed, so
//! a crash between the two re-reads that row; it never skips it.

use crate::vault::{StoreError, Vault};
use rusqlite::params;

/// SHA-256 of what identifies one native row's current state.
pub type RowVersion = [u8; 32];

impl Vault {
    /// Stored versions for one table of one source generation, in rowid order.
    pub fn sqlite_row_versions(
        &self,
        source_id: &str,
        generation: u64,
        table: &str,
    ) -> Result<Vec<(i64, RowVersion)>, StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT native_rowid, version FROM source_row_versions
             WHERE source_id=?1 AND generation=?2 AND table_name=?3
             ORDER BY native_rowid",
        )?;
        let rows = stmt.query_map(params![source_id, generation as i64, table], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Record versions for rows whose observations are already committed.
    pub fn record_sqlite_row_versions(
        &self,
        source_id: &str,
        generation: u64,
        table: &str,
        rows: &[(i64, RowVersion)],
    ) -> Result<(), StoreError> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self.conn().unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO source_row_versions(source_id, generation, table_name, native_rowid, version)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(source_id, generation, table_name, native_rowid)
                 DO UPDATE SET version=excluded.version",
            )?;
            for (rowid, version) in rows {
                stmt.execute(params![source_id, generation as i64, table, rowid, version])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Drop the versions kept for every other generation of this source. A
    /// new generation is a replaced file, so the old row versions describe
    /// nothing that still exists.
    pub fn prune_sqlite_row_versions(
        &self,
        source_id: &str,
        generation: u64,
    ) -> Result<(), StoreError> {
        self.conn().execute(
            "DELETE FROM source_row_versions WHERE source_id=?1 AND generation != ?2",
            params![source_id, generation as i64],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::vault::Vault;
    use tempfile::tempdir;

    #[test]
    fn versions_round_trip_per_generation_and_prune_drops_the_old_one() {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        v.conn().execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        let (a, b, b2, new) = ([1; 32], [2; 32], [3; 32], [4; 32]);
        v.record_sqlite_row_versions("src", 1, "part", &[(2, b), (1, a)])
            .unwrap();
        v.record_sqlite_row_versions("src", 1, "part", &[(2, b2)])
            .unwrap();
        v.record_sqlite_row_versions("src", 2, "part", &[(1, new)])
            .unwrap();
        assert_eq!(
            v.sqlite_row_versions("src", 1, "part").unwrap(),
            [(1, a), (2, b2)]
        );
        assert!(v
            .sqlite_row_versions("src", 1, "message")
            .unwrap()
            .is_empty());
        v.prune_sqlite_row_versions("src", 2).unwrap();
        assert!(v.sqlite_row_versions("src", 1, "part").unwrap().is_empty());
        assert_eq!(v.sqlite_row_versions("src", 2, "part").unwrap(), [(1, new)]);
    }
}
