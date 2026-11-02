//! The committed fixture tree, ingested with default settings from
//! `fixtures/providers`, is read in full: every fixture file is claimed by the
//! provider its directory names, nothing is skipped as unrecognized, every
//! JSONL line is a raw record, and the raw count reaches the inventory
//! `scripts/fixture-accounting.sh` checks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn providers_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/providers")
}

fn is_source_file(name: &str) -> bool {
    [".jsonl", ".jsonl.zstd", ".db", ".sqlite", ".sqlite3"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// Every fixture file below `dir`, with the provider directory that holds it.
fn fixture_files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(dir) {
        let entry = entry.expect("walk fixtures");
        let name = entry.file_name().to_string_lossy();
        if !entry.file_type().is_file() || !is_source_file(&name) {
            continue;
        }
        let rel = entry.path().strip_prefix(dir).expect("below fixtures");
        let provider = rel
            .components()
            .next()
            .expect("provider directory")
            .as_os_str()
            .to_string_lossy()
            .into_owned();
        files.push((entry.path().to_path_buf(), provider));
    }
    files.sort();
    files
}

/// Non-empty lines of a JSONL fixture: each is one raw record.
fn jsonl_lines(path: &Path) -> Option<i64> {
    if !path.to_string_lossy().ends_with(".jsonl") {
        return None;
    }
    let text = std::fs::read_to_string(path).expect("read fixture");
    Some(text.lines().filter(|line| !line.trim().is_empty()).count() as i64)
}

/// Rows of every table of a `.sqlite` fixture, as the accounting script
/// counts them. Some tables (a schema version row) are not evidence, so this
/// is a floor for the whole tree, not for one file. `.db` fixtures are not in
/// the script's inventory.
fn sqlite_rows(path: &Path) -> Option<i64> {
    if !path.to_string_lossy().ends_with(".sqlite") {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open sqlite fixture");
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .expect("list tables");
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .expect("query tables")
        .map(|row| row.expect("table name"))
        .collect();
    let mut rows = 0;
    for table in tables {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                row.get(0)
            })
            .expect("count rows");
        rows += n;
    }
    Some(rows)
}

#[test]
fn the_fixture_tree_ingests_every_file_with_its_provider() {
    // Discovery rejects `..` components, so the root is canonical here;
    // `fixture-accounting.sh` walks the relative `fixtures/providers`.
    let root = std::fs::canonicalize(providers_dir()).expect("fixtures/providers");
    let files = fixture_files(&root);
    let providers: std::collections::BTreeSet<&str> = files
        .iter()
        .map(|(_, provider)| provider.as_str())
        .collect();
    assert!(providers.len() >= 11, "{providers:?}");

    let dir = tempfile::tempdir().expect("vault dir");
    let mut vault = Vault::init(dir.path()).expect("init vault");
    let outcome = ingest(
        &mut vault,
        &IngestConfig {
            roots: vec![root.clone()],
            ..IngestConfig::default()
        },
    )
    .expect("ingest fixtures");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let skipped: Vec<_> = outcome
        .discoveries
        .iter()
        .filter(|d| d.decision != "included")
        .map(|d| &d.reason)
        .collect();
    assert_eq!(outcome.unrecognized, 0, "{skipped:?}");
    assert!(skipped.is_empty(), "{skipped:?}");

    let mut raw_by_source: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut stmt = vault
        .conn()
        .prepare(
            "SELECT s.path, s.provider, COUNT(r.id) FROM source_objects s \
             LEFT JOIN raw_records r ON r.source_id = s.id GROUP BY s.id",
        )
        .expect("prepare raw counts");
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .expect("query raw counts");
    for row in rows {
        let (path, provider, raw) = row.expect("raw count row");
        let path = std::fs::canonicalize(&path).expect("source path");
        raw_by_source.insert((path.display().to_string(), provider), raw);
    }

    let mut inventory = 0;
    let mut raw_total = 0;
    for (path, provider) in &files {
        let key = (path.display().to_string(), provider.clone());
        let Some(&raw) = raw_by_source.get(&key) else {
            panic!(
                "{} was not ingested as {provider} from root {}; sources: {:?}",
                path.display(),
                root.display(),
                raw_by_source.keys().collect::<Vec<_>>()
            );
        };
        raw_total += raw;
        assert!(raw > 0, "{}: no raw records", path.display());
        if let Some(lines) = jsonl_lines(path) {
            inventory += lines;
            assert!(
                raw >= lines,
                "{}: {raw} raw records for {lines} lines",
                path.display()
            );
        }
        inventory += sqlite_rows(path).unwrap_or(0);
    }
    assert_eq!(raw_by_source.len(), files.len(), "{raw_by_source:?}");
    assert!(
        inventory > 0 && raw_total >= inventory,
        "{raw_total} raw records for an inventory of {inventory}"
    );
}
