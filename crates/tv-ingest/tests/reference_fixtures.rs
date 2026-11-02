//! Files no provider claims are skipped and counted by default. The generic
//! reference adapters read them only when a pass opts in.

use std::path::PathBuf;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn reference_fixtures() -> PathBuf {
    std::fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reference"),
    )
    .unwrap()
}

fn providers(v: &Vault) -> Vec<String> {
    let mut stmt = v
        .conn()
        .prepare("SELECT DISTINCT provider FROM source_objects ORDER BY provider")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn reference_fixtures_are_skipped_unless_opted_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let skipped = ingest(
        &mut v,
        &IngestConfig {
            roots: vec![reference_fixtures()],
            ..IngestConfig::default()
        },
    )
    .unwrap();
    assert_eq!(skipped.unrecognized, 3);
    assert!(skipped.sources_all_skipped());
    assert_eq!(skipped.stats.inserted, 0);

    let read = ingest(
        &mut v,
        &IngestConfig {
            roots: vec![reference_fixtures()],
            include_unrecognized: true,
            ..IngestConfig::default()
        },
    )
    .unwrap();
    assert!(read.errors.is_empty(), "{:?}", read.errors);
    assert_eq!(read.unrecognized, 0);
    assert!(read.stats.inserted > 0);
    assert_eq!(providers(&v), vec!["reference", "reference-sqlite"]);
    assert!(v.verify().unwrap().ok);
}
