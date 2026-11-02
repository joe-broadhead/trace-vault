//! Row-level change detection for SQLite sources.
//!
//! Providers update SQLite rows in place. OpenCode rewrites `part.data` while
//! a reply streams and moves `session.time_updated`; Hermes and OpenClaw
//! rewrite session rows. When a pass finds the file changed, it versions every
//! row of every cursor table in the snapshot and compares each version with
//! the one stored when that row was last observed. Only rows whose version
//! moved are read again, and the vault records each as a new observation of
//! the same coordinate. Unchanged rows are not read.
//!
//! Re-reading uses the adapter's own composite cursor: a cursor that puts
//! every other table past its end and one table just before a run of rowids
//! makes `read_sqlite_batch` return exactly that run. This relies on the
//! contract every composite-cursor adapter keeps: each key reads its table by
//! `rowid > hwm ORDER BY rowid` and writes every key back.

use crate::sqlite_snap::{quote_ident, CursorTable, SnapshotError};
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use tv_domain::hash::ContentHash;
pub use tv_store::sqlite_rows::RowVersion;

/// Update clocks, in order of preference. A table with one of these columns
/// is versioned by that clock and the byte length of every column, which
/// SQLite reads without loading large values. Any other table is versioned by
/// its full content. A row rewritten to the same length without its clock
/// moving is therefore not seen on a clocked table.
const CLOCK_COLUMNS: [&str; 2] = ["time_updated", "updated_at"];

/// Row versions for one cursor table of a snapshot.
#[derive(Debug)]
pub struct TableScan {
    pub cursor: CursorTable,
    /// Every row of the table, in rowid order.
    pub rows: Vec<(i64, RowVersion)>,
    /// Indexes into `rows` of rows at or below the high-water mark whose
    /// version differs from the stored one, or was never stored.
    pub changed: Vec<usize>,
    /// Rows were observed in this table, and it is now empty or gone: the
    /// provider reset its id space, so a rowid no longer names an observed
    /// row. A partial rebuild needs no reset: each row whose version moved is
    /// re-read like any other update.
    pub id_space_reset: bool,
}

/// Version every row of `cursor.table` and compare the rows at or below the
/// high-water mark with `stored` (rowid order).
pub fn scan_table(
    conn: &Connection,
    cursor: CursorTable,
    stored: &[(i64, RowVersion)],
) -> Result<TableScan, SnapshotError> {
    let rows = row_versions(conn, cursor.table)?;
    let mut changed = Vec::new();
    let mut next = 0usize;
    for (i, (rowid, version)) in rows.iter().enumerate() {
        if *rowid > cursor.hwm {
            break;
        }
        while next < stored.len() && stored[next].0 < *rowid {
            next += 1;
        }
        match stored.get(next) {
            Some((r, v)) if r == rowid && v == version => {}
            _ => changed.push(i),
        }
    }
    // With nothing stored (a vault from before row versions) there is no
    // evidence of a reset.
    let id_space_reset = rows.is_empty() && cursor.hwm > 0 && !stored.is_empty();
    Ok(TableScan {
        cursor,
        rows,
        changed,
        id_space_reset,
    })
}

/// Versions of every row of `table`, in rowid order.
pub fn row_versions(
    conn: &Connection,
    table: &str,
) -> Result<Vec<(i64, RowVersion)>, SnapshotError> {
    let columns: Vec<String> = {
        let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")?;
        let names = stmt.query_map([table], |r| r.get(0))?;
        names.collect::<Result<_, _>>()?
    };
    // A cursor may name a table this file lacks (OpenCode writes every key).
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    let clock = CLOCK_COLUMNS
        .iter()
        .find(|c| columns.iter().any(|name| name == *c));
    let sql = match clock {
        Some(clock) => {
            let lengths: Vec<String> = columns
                .iter()
                .map(|c| format!("octet_length({})", quote_ident(c)))
                .collect();
            format!(
                "SELECT rowid, {}, {} FROM {} ORDER BY rowid",
                quote_ident(clock),
                lengths.join(", "),
                quote_ident(table)
            )
        }
        None => format!("SELECT rowid, * FROM {} ORDER BY rowid", quote_ident(table)),
    };
    let mut stmt = conn.prepare(&sql)?;
    let width = stmt.column_count();
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Some(row) = rows.next()? {
        buf.clear();
        buf.extend_from_slice(if clock.is_some() {
            b"clock\0"
        } else {
            b"content\0"
        });
        for i in 1..width {
            encode_cell(&mut buf, row.get_ref(i)?);
        }
        out.push((row.get(0)?, digest(&buf)));
    }
    Ok(out)
}

/// Type-tagged, length-prefixed, so integer 1, text "1", and NULL differ and
/// no two rows encode alike.
fn encode_cell(buf: &mut Vec<u8>, cell: ValueRef<'_>) {
    match cell {
        ValueRef::Null => buf.push(b'N'),
        ValueRef::Integer(n) => {
            buf.push(b'I');
            buf.extend_from_slice(&n.to_le_bytes());
        }
        ValueRef::Real(f) => {
            buf.push(b'F');
            buf.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            buf.push(if matches!(cell, ValueRef::Text(_)) {
                b'T'
            } else {
                b'B'
            });
            buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            buf.extend_from_slice(bytes);
        }
    }
}

fn digest(bytes: &[u8]) -> RowVersion {
    let hex = ContentHash::sha256_bytes(bytes).hex;
    let nibble = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        _ => c - b'a' + 10,
    };
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
        *byte = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    out
}

/// One run of consecutive changed rows of a table.
#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    /// Read rows with a rowid above this one.
    pub after: i64,
    /// How many rows to read.
    pub len: usize,
    /// Indexes into [`TableScan::rows`] of the rows in the run.
    pub rows: std::ops::Range<usize>,
}

/// Changed rows grouped into runs of at most `max_len` rows that are adjacent
/// in the snapshot, so `rowid > after LIMIT len` returns exactly each run.
pub fn changed_runs(scan: &TableScan, max_len: usize) -> Vec<Run> {
    let max_len = max_len.max(1);
    let mut runs: Vec<Run> = Vec::new();
    for &i in &scan.changed {
        match runs.last_mut() {
            Some(run) if run.rows.end == i && run.len < max_len => {
                run.rows.end = i + 1;
                run.len += 1;
            }
            _ => runs.push(Run {
                after: scan.rows[i].0 - 1,
                len: 1,
                rows: i..i + 1,
            }),
        }
    }
    runs
}

/// A position for a composite cursor that reads only `key`'s rows after
/// `after`: every other table key is placed past its end.
pub fn revisit_position(position: &str, key: &str, after: i64) -> Result<String, SnapshotError> {
    let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(position) else {
        return Err(SnapshotError::Cursor(format!(
            "cannot re-read `{key}` rows: the cursor is not a composite position"
        )));
    };
    for (k, v) in map.iter_mut() {
        if v.is_i64() && !k.contains('#') {
            *v = serde_json::json!(i64::MAX);
        }
    }
    map.insert(key.to_string(), serde_json::json!(after));
    Ok(serde_json::Value::Object(map).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE plain (id TEXT, body TEXT);
             INSERT INTO plain VALUES ('a', 'x'), ('b', 'y'), ('c', 'z');
             CREATE TABLE clocked (id TEXT, time_updated INTEGER, data TEXT);
             INSERT INTO clocked VALUES ('a', 1, 'hello'), ('b', 1, 'world');",
        )
        .unwrap();
        c
    }

    fn table(key: &str, table: &'static str, hwm: i64) -> CursorTable {
        CursorTable {
            key: key.into(),
            table,
            hwm,
        }
    }

    #[test]
    fn content_rows_change_on_any_cell_and_unchanged_rows_match() {
        let c = conn();
        let before = row_versions(&c, "plain").unwrap();
        c.execute("UPDATE plain SET body = 'y2' WHERE id = 'b'", [])
            .unwrap();
        let scan = scan_table(&c, table("session", "plain", 3), &before).unwrap();
        assert_eq!(scan.changed, [1]);
        assert!(!scan.id_space_reset);
        // Integer 1 and text "1" are different content.
        let one = row_versions(&c, "plain").unwrap();
        c.execute("UPDATE plain SET body = 1 WHERE id = 'a'", [])
            .unwrap();
        c.execute("UPDATE plain SET body = '1' WHERE id = 'c'", [])
            .unwrap();
        let after = row_versions(&c, "plain").unwrap();
        assert_ne!(one[0].1, after[0].1);
        assert_ne!(after[0].1, after[2].1);
    }

    #[test]
    fn clocked_rows_change_on_the_clock_or_a_length() {
        let c = conn();
        let before = row_versions(&c, "clocked").unwrap();
        c.execute("UPDATE clocked SET time_updated = 2 WHERE id = 'a'", [])
            .unwrap();
        c.execute("UPDATE clocked SET data = 'world!' WHERE id = 'b'", [])
            .unwrap();
        let scan = scan_table(&c, table("part", "clocked", 2), &before).unwrap();
        assert_eq!(scan.changed, [0, 1]);
    }

    #[test]
    fn rows_above_the_mark_are_versioned_but_not_compared() {
        let c = conn();
        let scan = scan_table(&c, table("session", "plain", 1), &[]).unwrap();
        assert_eq!(scan.rows.len(), 3);
        assert_eq!(scan.changed, [0], "a row never stored is read again");
        assert!(!scan.id_space_reset, "nothing stored is no reset evidence");
    }

    #[test]
    fn only_an_emptied_or_dropped_table_is_an_id_space_reset() {
        let c = conn();
        let stored = row_versions(&c, "plain").unwrap();
        c.execute("DELETE FROM plain", []).unwrap();
        let scan = scan_table(&c, table("session", "plain", 3), &stored).unwrap();
        assert!(scan.id_space_reset);
        c.execute("DROP TABLE plain", []).unwrap();
        let scan = scan_table(&c, table("session", "plain", 3), &stored).unwrap();
        assert!(scan.id_space_reset);
        // A rebuild that leaves rows is read row by row.
        let c = conn();
        c.execute_batch("DELETE FROM plain; INSERT INTO plain VALUES ('q', 'new');")
            .unwrap();
        let scan = scan_table(&c, table("session", "plain", 3), &stored).unwrap();
        assert!(!scan.id_space_reset);
        assert_eq!(scan.changed, [0]);
        // So is a deleted tip row next to updated older rows.
        let c = conn();
        c.execute_batch("DELETE FROM plain WHERE id = 'c'; UPDATE plain SET body = 'u';")
            .unwrap();
        let scan = scan_table(&c, table("session", "plain", 3), &stored).unwrap();
        assert!(!scan.id_space_reset);
        assert_eq!(scan.changed, [0, 1]);
    }

    #[test]
    fn runs_cover_adjacent_changed_rows_and_respect_the_cap() {
        let rows: Vec<(i64, RowVersion)> =
            [2, 3, 5, 9, 10, 11].iter().map(|r| (*r, [0; 32])).collect();
        let scan = TableScan {
            cursor: table("part", "part", 11),
            rows,
            changed: vec![0, 1, 3, 4, 5],
            id_space_reset: false,
        };
        assert_eq!(
            changed_runs(&scan, 2),
            [
                Run {
                    after: 1,
                    len: 2,
                    rows: 0..2
                },
                Run {
                    after: 8,
                    len: 2,
                    rows: 3..5
                },
                Run {
                    after: 10,
                    len: 1,
                    rows: 5..6
                },
            ]
        );
    }

    #[test]
    fn revisit_position_parks_every_other_table() {
        let pos = revisit_position(r#"{"session":4,"part":9,"x#m":1}"#, "part", 6).unwrap();
        let v: serde_json::Value = serde_json::from_str(&pos).unwrap();
        assert_eq!(v["part"], 6);
        assert_eq!(v["session"], i64::MAX);
        assert_eq!(v["x#m"], 1);
        assert!(revisit_position("12", "part", 1).is_err());
    }
}
