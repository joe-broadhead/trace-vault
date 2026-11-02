//! `vault.lock` model: one writer at a time, readers never take the lock.
//!
//! The lock is an OS file lock on its own file description, so a second
//! handle in the same process contends exactly like a second process.

use std::sync::mpsc;
use std::time::Duration;
use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::vault::StoreError;
use tv_store::Vault;

/// Commit one raw record so a reader has something to see.
fn commit_one(v: &mut Vault, root: &std::path::Path) {
    let inst = tv_domain::source::make_installation(vec![root.to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_lock".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: root.join("a.jsonl"),
        portable_path: "a.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"type":"message","id":"1"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "message".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-27".into(),
            snapshot_id: None,
            native_id: Some("1".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(serde_json::from_slice(bytes).unwrap()),
    };
    let after = SourceCursor {
        position: "27".into(),
        generation: 1,
        content_fingerprint: Some(hash.hex),
    };
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
        &[rec],
        &[],
        1024,
        false,
    )
    .unwrap();
}

fn user_version(root: &std::path::Path) -> i32 {
    let conn = rusqlite::Connection::open(root.join("vault.sqlite3")).unwrap();
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn writer_excludes_writer() {
    let dir = tempdir().unwrap();
    let _holder = Vault::init(dir.path()).unwrap();
    match Vault::open_with_lock_timeout(dir.path(), Duration::ZERO) {
        Err(StoreError::Busy { lock_path, .. }) => {
            assert_eq!(lock_path, dir.path().join("vault.lock"));
        }
        Err(err) => panic!("expected Busy, got {err}"),
        Ok(_) => panic!("a second writer must not take vault.lock"),
    }
    assert!(matches!(
        Vault::init_with_lock_timeout(dir.path(), Duration::ZERO),
        Err(StoreError::Busy { .. })
    ));
}

#[test]
fn busy_writer_waits_for_its_timeout_and_names_the_lock() {
    let dir = tempdir().unwrap();
    let _holder = Vault::init(dir.path()).unwrap();
    let timeout = Duration::from_millis(50);
    let err = match Vault::open_with_lock_timeout(dir.path(), timeout) {
        Err(err) => err,
        Ok(_) => panic!("a second writer must not take vault.lock"),
    };
    match &err {
        StoreError::Busy { waited, .. } => assert!(*waited >= timeout, "{waited:?}"),
        other => panic!("expected Busy, got {other}"),
    }
    let text = err.to_string();
    assert!(text.contains("vault is busy"), "{text}");
    assert!(text.contains("vault.lock"), "{text}");
}

#[test]
fn waiting_writer_gets_the_lock_once_the_holder_releases_it() {
    let dir = tempdir().unwrap();
    let holder = Vault::init(dir.path()).unwrap();
    let root = dir.path().to_path_buf();
    let (ready_tx, ready_rx) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        ready_tx.send(()).unwrap();
        Vault::open_with_lock_timeout(&root, Duration::from_secs(60)).map(|_| ())
    });
    ready_rx.recv().unwrap();
    drop(holder);
    waiter
        .join()
        .unwrap()
        .expect("the waiting writer must open after the holder exits");
}

#[test]
fn reader_succeeds_while_writer_holds_lock() {
    let dir = tempdir().unwrap();
    let mut writer = Vault::init(dir.path()).unwrap();
    commit_one(&mut writer, dir.path());

    let reader = Vault::open_read_only(dir.path()).expect("reader must not need vault.lock");
    assert!(reader.is_read_only());
    assert!(!writer.is_read_only());
    assert_eq!(reader.status().unwrap().raw_records, 1);
    assert_eq!(reader.status_exact().unwrap().raw_records, 1);
    assert!(reader.list_sessions(10).unwrap().is_empty());
    assert!(reader.verify().unwrap().raw_count >= 1);

    // The writer keeps its lock while readers come and go.
    assert!(matches!(
        Vault::open_with_lock_timeout(dir.path(), Duration::ZERO),
        Err(StoreError::Busy { .. })
    ));
}

#[test]
fn reader_cannot_write() {
    let dir = tempdir().unwrap();
    drop(Vault::init(dir.path()).unwrap());
    let reader = Vault::open_read_only(dir.path()).unwrap();
    assert!(reader.set_config("k", "v").is_err());
    assert!(reader.get_config("k").unwrap().is_none());
}

#[test]
fn reader_opens_a_closed_vault_and_creates_no_lock() {
    let dir = tempdir().unwrap();
    drop(Vault::init(dir.path()).unwrap());
    std::fs::remove_file(dir.path().join("vault.lock")).unwrap();
    let reader = Vault::open_read_only(dir.path()).unwrap();
    assert_eq!(reader.status().unwrap().raw_records, 0);
    assert!(!dir.path().join("vault.lock").exists());
}

#[test]
fn reader_needs_an_existing_vault() {
    let dir = tempdir().unwrap();
    assert!(matches!(
        Vault::open_read_only(dir.path()),
        Err(StoreError::NotFound(_))
    ));
    assert!(!dir.path().join("vault.sqlite3").exists());
    assert!(!dir.path().join("vault.lock").exists());
}

#[test]
fn reader_never_migrates_an_older_schema() {
    let dir = tempdir().unwrap();
    drop(Vault::init(dir.path()).unwrap());
    let current = user_version(dir.path());
    let conn = rusqlite::Connection::open(dir.path().join("vault.sqlite3")).unwrap();
    // Undo the newest migration (it adds the sealed-payload flags) as well as
    // the version, so the writer below has something real to apply.
    conn.execute_batch(&format!(
        "ALTER TABLE events DROP COLUMN payload_sealed;
         ALTER TABLE tool_executions DROP COLUMN metadata_sealed;
         PRAGMA user_version = {};",
        current - 1
    ))
    .unwrap();
    drop(conn);

    match Vault::open_read_only(dir.path()) {
        Err(StoreError::SchemaUpgradeRequired { found, supported }) => {
            assert_eq!((found, supported), (current - 1, current));
        }
        Err(err) => panic!("expected SchemaUpgradeRequired, got {err}"),
        Ok(_) => panic!("a reader must not open an older schema"),
    }
    assert_eq!(user_version(dir.path()), current - 1, "reader migrated");

    // A writer upgrades it.
    drop(Vault::open(dir.path()).unwrap());
    assert_eq!(user_version(dir.path()), current);
    assert!(Vault::open_read_only(dir.path()).is_ok());
}

#[test]
fn reader_fails_closed_on_a_newer_schema() {
    let dir = tempdir().unwrap();
    drop(Vault::init(dir.path()).unwrap());
    let conn = rusqlite::Connection::open(dir.path().join("vault.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA user_version = 9999;").unwrap();
    drop(conn);
    assert!(matches!(
        Vault::open_read_only(dir.path()),
        Err(StoreError::Migrate(
            tv_store::migrate::MigrateError::NewerSchema { found: 9999, .. }
        ))
    ));
}

#[test]
fn reader_leaves_the_blob_delete_outbox_to_writers() {
    let dir = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    v.conn()
        .execute(
            "INSERT INTO blob_delete_outbox(hash_hex, path, state, enqueued_at, last_error)
             VALUES ('ab12', 'ab/ab12', 'pending_delete', '2026-01-01T00:00:00Z', NULL)",
            [],
        )
        .unwrap();
    drop(v);
    let pending = |v: &Vault| -> i64 {
        v.conn()
            .query_row("SELECT COUNT(*) FROM blob_delete_outbox", [], |r| r.get(0))
            .unwrap()
    };

    let reader = Vault::open_read_only(dir.path()).unwrap();
    assert_eq!(pending(&reader), 1, "a reader must not drain the outbox");
    drop(reader);

    let writer = Vault::open(dir.path()).unwrap();
    assert_eq!(pending(&writer), 0, "a writer drains the outbox on open");
}
