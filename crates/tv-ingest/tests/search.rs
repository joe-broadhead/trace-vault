//! `Vault::search` over a fixture vault: FTS punctuation, errors, read-only.

use std::path::PathBuf;
use tempfile::tempdir;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn fixtures_root() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"))
        .expect("canonicalize fixtures root")
}

fn ingested(rebuild: bool) -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let cfg = IngestConfig {
        roots: vec![fixtures_root()],
        ..Default::default()
    };
    ingest(&mut v, &cfg).expect("ingest fixtures");
    if rebuild {
        v.rebuild_derived().expect("rebuild derived");
    }
    (dir, v)
}

/// Add one indexed document whose body holds FTS-hostile punctuation.
fn index_doc(v: &Vault, doc_id: &str, body: &str) {
    for sql in [
        "INSERT INTO search_docs(doc_id, session_id, event_id, kind, title, body_redacted, updated_at)
         VALUES (?1, NULL, NULL, 'event', 'test/doc', ?2, '')",
        "INSERT INTO search_fts(doc_id, session_id, event_id, kind, title, body)
         VALUES (?1, NULL, NULL, 'event', 'test/doc', ?2)",
    ] {
        v.conn()
            .execute(sql, rusqlite::params![doc_id, body])
            .unwrap();
    }
}

#[test]
fn punctuation_queries_match_instead_of_failing_silently() {
    let (_dir, v) = ingested(true);
    index_doc(
        &v,
        "sdoc_punct",
        r#"edited src/main.rs to fix the foo-bar crash; said "quoted words" twice"#,
    );
    for q in [
        "foo-bar",
        "src/main.rs",
        "\"quoted words\"",
        "main.rs crash",
        "fo*",
        "NOT foo-bar",
    ] {
        let hits = v
            .search(q, 10)
            .unwrap_or_else(|e| panic!("search {q:?}: {e}"));
        let ok = if q.starts_with("NOT") {
            // `NOT` is a word to match, not an operator, and no doc has it.
            hits.is_empty()
        } else {
            hits.iter().any(|h| h.doc_id == "sdoc_punct")
        };
        assert!(ok, "query {q:?} -> {hits:?}");
    }
}

#[test]
fn fixture_text_is_searchable() {
    let (_dir, v) = ingested(true);
    let hits = v.search("hello fixture", 50).unwrap();
    assert!(!hits.is_empty(), "fixtures contain 'hello fixture'");
}

#[test]
fn punctuation_only_query_is_an_explicit_error() {
    let (_dir, v) = ingested(true);
    let err = v.search("-- **", 10).unwrap_err().to_string();
    assert!(err.contains("letters or digits"), "{err}");
    assert!(v.search("   ", 10).unwrap().is_empty());
}

#[test]
fn search_never_builds_the_index_on_a_read() {
    let (_dir, v) = ingested(false);
    let err = v.search("hello", 10).unwrap_err().to_string();
    assert!(err.contains("trace-vault rebuild"), "{err}");
    let docs: i64 = v
        .conn()
        .query_row("SELECT COUNT(*) FROM search_docs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(docs, 0, "search must not write the index");
}
