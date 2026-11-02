//! Derived projections are disposable and must rebuild byte-identically.

use std::path::PathBuf;
use tempfile::tempdir;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn fixtures_root() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"))
        .expect("canonicalize fixtures root")
}

fn ingested_vault() -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let cfg = IngestConfig {
        roots: vec![fixtures_root()],
        ..Default::default()
    };
    ingest(&mut v, &cfg).expect("ingest fixtures");
    v.rebuild_derived().expect("rebuild derived");
    (dir, v)
}

/// Every row of every derived table, rendered and sorted.
fn dump_derived(v: &Vault) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for t in [
        "turns",
        "branches",
        "correlations",
        "usage_records",
        "file_effects",
        "repository_locations",
        "repositories",
        "search_docs",
        "search_fts",
    ] {
        let mut stmt = v.conn().prepare(&format!("SELECT * FROM {t}")).unwrap();
        let cols = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |r| {
                let mut cells = Vec::with_capacity(cols);
                for i in 0..cols {
                    let cell: rusqlite::types::Value = r.get(i)?;
                    cells.push(format!("{cell:?}"));
                }
                Ok(cells.join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.sort();
        out.push((t.to_string(), rows));
    }
    out
}

#[test]
fn rebuild_is_byte_stable() {
    let (_dir, v) = ingested_vault();
    let first = dump_derived(&v);
    assert!(
        first
            .iter()
            .any(|(t, rows)| t == "search_docs" && !rows.is_empty()),
        "fixtures must produce search docs"
    );
    v.rebuild_derived().unwrap();
    let second = dump_derived(&v);
    for ((table, a), (_, b)) in first.iter().zip(second.iter()) {
        assert_eq!(a, b, "derived table {table} changed across rebuilds");
    }
}

#[test]
fn stale_search_index_is_reported_not_failed() {
    let (_dir, v) = ingested_vault();
    let mismatched = |rep: &tv_store::verify::VerifyReport| {
        rep.notes
            .iter()
            .any(|n| n.starts_with("search_payload_mismatches="))
    };
    let rep = v.verify().unwrap();
    assert!(rep.ok, "{:?}", rep.notes);
    assert!(!mismatched(&rep), "{:?}", rep.notes);

    // A body that no longer matches the current redactor is a hard failure
    // when the index claims to be current...
    let doc: String = v
        .conn()
        .query_row(
            "SELECT doc_id FROM search_docs WHERE kind='event' ORDER BY doc_id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for sql in [
        "UPDATE search_docs SET body_redacted='old redactor output' WHERE doc_id=?1",
        "UPDATE search_fts SET body='old redactor output' WHERE doc_id=?1",
    ] {
        v.conn().execute(sql, [&doc]).unwrap();
    }
    let rep = v.verify().unwrap();
    assert!(!rep.ok);
    assert!(mismatched(&rep), "{:?}", rep.notes);

    // ...but only a stale-index note when an older derivation built it, so an
    // upgrade or an old backup can still verify (and restore) before rebuild.
    v.conn()
        .execute(
            "UPDATE derivation_runs SET version='m3-derive-0.3.1-tombstone-turns'",
            [],
        )
        .unwrap();
    let rep = v.verify().unwrap();
    assert!(rep.ok, "{:?}", rep.notes);
    assert!(!mismatched(&rep), "{:?}", rep.notes);
    assert!(
        rep.notes
            .iter()
            .any(|n| n.starts_with("search_index_stale=true") && n.contains("trace-vault rebuild")),
        "{:?}",
        rep.notes
    );

    v.rebuild_derived().unwrap();
    let rep = v.verify().unwrap();
    assert!(rep.ok, "{:?}", rep.notes);
    assert!(
        !rep.notes
            .iter()
            .any(|n| n.starts_with("search_index_stale")),
        "{:?}",
        rep.notes
    );
}
