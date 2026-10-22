//! A later message must not replace the session row's metadata with `{}`.

use std::path::PathBuf;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

#[test]
fn goose_session_metadata_survives_messages() {
    let root = std::fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/providers/goose"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut vault = Vault::init(dir.path()).unwrap();
    let outcome = ingest(
        &mut vault,
        &IngestConfig {
            roots: vec![root],
            ..IngestConfig::default()
        },
    )
    .unwrap();
    assert!(
        outcome.errors.is_empty(),
        "{:?} discoveries={:?}",
        outcome.errors,
        outcome.discoveries
    );
    let session = vault
        .get_session("fixture")
        .unwrap()
        .expect("goose session");
    assert_eq!(session["native_session_id"], "fixture");
    let meta = &session["metadata"];
    assert_eq!(meta["session_type"], "user");
    assert_eq!(meta["name"], "fixture");
    drop(vault);
    let conn = rusqlite::Connection::open(dir.path().join("vault.sqlite3")).unwrap();
    let (name, status): (String, String) = conn
        .query_row("SELECT tool_name, status FROM tool_executions", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(name, "read");
    assert_eq!(status, "success");
}
