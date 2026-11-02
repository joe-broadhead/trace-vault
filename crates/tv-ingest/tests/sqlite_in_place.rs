//! SQLite rows updated in place become one new observation each.
//!
//! OpenCode rewrites `part.data` while a reply streams; Hermes rewrites session
//! rows. Any changed row used to reset the source generation, so every row of
//! the database was inserted again under new coordinates on each pass.

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use tempfile::{tempdir, TempDir};
use tv_ingest::{ingest, IngestConfig, IngestOutcome};
use tv_store::Vault;

const T0: i64 = 1_767_225_600_000;

struct Store {
    _dir: TempDir,
    root: PathBuf,
    db: PathBuf,
}

/// An OpenCode store with one session, `parts` messages and one part each.
fn opencode_store(parts: usize) -> Store {
    let dir = tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("opencode")).unwrap();
    let db = root.join("opencode/opencode.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "CREATE TABLE session (id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, directory TEXT,
             time_created INTEGER, time_updated INTEGER, version TEXT, share_url TEXT, revert TEXT);
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT,
             time_created INTEGER, time_updated INTEGER, data TEXT);
         CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT,
             time_created INTEGER, time_updated INTEGER, data TEXT);",
    )
    .unwrap();
    c.execute(
        "INSERT INTO session (id, title, time_created, time_updated) VALUES ('ses', 't', ?1, ?1)",
        [T0],
    )
    .unwrap();
    for i in 0..parts {
        let at = T0 + i as i64;
        c.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data)
             VALUES (?1, 'ses', ?2, ?2, '{\"role\":\"assistant\"}')",
            rusqlite::params![format!("m{i}"), at],
        )
        .unwrap();
        c.execute(
            "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data)
             VALUES (?1, ?2, 'ses', ?3, ?3, ?4)",
            rusqlite::params![
                format!("p{i}"),
                format!("m{i}"),
                at,
                format!("{{\"type\":\"text\",\"text\":\"chunk {i}\"}}")
            ],
        )
        .unwrap();
    }
    Store {
        _dir: dir,
        root,
        db,
    }
}

fn pass(v: &mut Vault, root: &Path) -> IngestOutcome {
    let out = ingest(
        v,
        &IngestConfig {
            roots: vec![root.to_path_buf()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert!(out.partial.is_empty(), "{:?}", out.partial);
    out
}

fn count(v: &Vault, sql: &str) -> i64 {
    v.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn assert_verifies(v: &Vault) {
    let report = v.verify().unwrap();
    assert!(report.ok, "{:#?}", report.notes);
}

#[test]
fn an_updated_opencode_part_is_one_new_observation_of_its_coordinate() {
    let store = opencode_store(40);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    let first = pass(&mut v, &store.root);
    assert_eq!(first.stats.inserted, 81);

    Connection::open(&store.db)
        .unwrap()
        .execute(
            "UPDATE part SET data = '{\"type\":\"text\",\"text\":\"chunk 7, streamed further\"}',
                             time_updated = ?1
             WHERE id = 'p7'",
            [T0 + 1_000],
        )
        .unwrap();
    let second = pass(&mut v, &store.root);
    assert_eq!(second.stats.inserted, 1, "{:?}", second.stats);
    assert_eq!(second.stats.observed, 1, "unchanged rows were read again");
    assert_eq!(count(&v, "SELECT COUNT(*) FROM raw_records"), 82);
    assert_eq!(
        count(&v, "SELECT MAX(generation) FROM source_objects"),
        1,
        "an in-place update must not start a new generation"
    );
    // Both observations share the coordinate; the older one is kept.
    let coords: Vec<String> = {
        let mut stmt = v
            .conn()
            .prepare("SELECT coordinate FROM raw_records WHERE native_id = 'p7'")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    assert_eq!(coords.len(), 2);
    assert_eq!(coords[0], coords[1]);
    // The event now shows the newest text and points at the newest raw.
    let payload: String = v
        .conn()
        .query_row(
            "SELECT e.payload_json FROM events e JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.native_id = 'p7'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(payload.contains("streamed further"), "{payload}");
    assert_verifies(&v);
}

#[test]
fn a_pass_over_a_changed_file_with_unchanged_rows_reads_nothing() {
    let store = opencode_store(20);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    let raws = count(&v, "SELECT COUNT(*) FROM raw_records");

    // The file changes (header, size) but no cursor table does.
    Connection::open(&store.db)
        .unwrap()
        .execute_batch("CREATE TABLE kv (k TEXT); INSERT INTO kv VALUES ('x');")
        .unwrap();
    let again = pass(&mut v, &store.root);
    assert_eq!(again.stats.observed, 0, "{:?}", again.stats);
    assert_eq!(again.stats.inserted, 0);
    assert_eq!(count(&v, "SELECT COUNT(*) FROM raw_records"), raws);
    assert_eq!(count(&v, "SELECT MAX(generation) FROM source_objects"), 1);

    // An update that rewrites a row to identical content is no new evidence.
    Connection::open(&store.db)
        .unwrap()
        .execute("UPDATE part SET data = data WHERE id = 'p3'", [])
        .unwrap();
    let same = pass(&mut v, &store.root);
    assert_eq!(same.stats.inserted, 0);
    assert_verifies(&v);
}

#[test]
fn cursor_and_batch_rows_stay_small_as_the_store_grows() {
    let store = opencode_store(400);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    Connection::open(&store.db)
        .unwrap()
        .execute("UPDATE session SET time_updated = ?1", [T0 + 9_999])
        .unwrap();
    pass(&mut v, &store.root);

    let fingerprint = count(
        &v,
        "SELECT MAX(LENGTH(content_fingerprint)) FROM source_cursors",
    );
    let batch = count(
        &v,
        "SELECT MAX(MAX(LENGTH(cursor_before)), MAX(LENGTH(cursor_after))) FROM ingest_batches",
    );
    assert!(
        fingerprint < 512,
        "cursor fingerprint is {fingerprint} bytes"
    );
    assert!(batch < 256, "a batch cursor is {batch} bytes");
    assert_eq!(
        count(&v, "SELECT COUNT(*) FROM source_row_versions"),
        801,
        "one version per native row"
    );
}

#[test]
fn a_reused_rowid_is_a_new_observation() {
    let store = opencode_store(5);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    let c = Connection::open(&store.db).unwrap();
    let tip: i64 = c
        .query_row("SELECT MAX(rowid) FROM part", [], |r| r.get(0))
        .unwrap();
    c.execute_batch(
        "DELETE FROM part WHERE id = 'p4';
         INSERT INTO part (id, message_id, session_id, time_created, time_updated, data)
         VALUES ('p9', 'm4', 'ses', 1, 1, '{\"type\":\"text\",\"text\":\"replacement\"}');",
    )
    .unwrap();
    let reused: i64 = c
        .query_row("SELECT rowid FROM part WHERE id = 'p9'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(reused, tip, "SQLite reuses the deleted tip rowid");
    drop(c);
    let out = pass(&mut v, &store.root);
    assert_eq!(out.stats.inserted, 1, "{:?}", out.stats);
    assert_eq!(
        count(
            &v,
            "SELECT COUNT(*) FROM raw_records WHERE native_id = 'p9'"
        ),
        1
    );
    assert_verifies(&v);
}

#[test]
fn a_replaced_file_starts_a_new_generation() {
    let store = opencode_store(3);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    let copy = store.root.join("opencode/opencode.db.new");
    std::fs::copy(&store.db, &copy).unwrap();
    std::fs::rename(&copy, &store.db).unwrap();
    let out = pass(&mut v, &store.root);
    if cfg!(unix) {
        assert_eq!(count(&v, "SELECT MAX(generation) FROM source_objects"), 2);
        assert_eq!(out.stats.inserted, 7);
    }
    assert_verifies(&v);
}

#[test]
fn a_hermes_session_rewritten_in_place_is_one_new_observation() {
    let dir = tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".hermes")).unwrap();
    let db = root.join(".hermes/state.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (31);
         CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, model TEXT,
             started_at REAL, ended_at REAL, title TEXT, cwd TEXT,
             message_count INTEGER, tool_call_count INTEGER);
         CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT,
             tool_call_id TEXT, tool_calls TEXT, tool_name TEXT, timestamp REAL,
             finish_reason TEXT, active INTEGER);
         INSERT INTO sessions (id, started_at, message_count) VALUES ('h1', 1710000000.0, 1);
         INSERT INTO messages (session_id, role, content, timestamp)
             VALUES ('h1', 'user', 'hi', 1710000001.0);",
    )
    .unwrap();
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &root);
    c.execute_batch(
        "UPDATE sessions SET ended_at = 1710000009.0, message_count = 2 WHERE id = 'h1';
         INSERT INTO messages (session_id, role, content, timestamp)
             VALUES ('h1', 'assistant', 'hello', 1710000002.0);",
    )
    .unwrap();
    let out = pass(&mut v, &root);
    assert_eq!(
        out.stats.inserted, 2,
        "one new message, one session revision"
    );
    assert_eq!(out.stats.observed, 2);
    let ended: Option<String> = v
        .conn()
        .query_row(
            "SELECT ended_at FROM sessions WHERE native_session_id = 'h1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ended.as_deref(), Some("2024-03-09T16:00:09Z"));
    assert_verifies(&v);
}

fn pi_durable_store() -> (TempDir, PathBuf, PathBuf) {
    let dir = tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let sessions = root.join("pi-durable/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let db = sessions.join("hr-1.sqlite");
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE conversations (id INTEGER PRIMARY KEY, owner_conversation_id INTEGER,
                 owner_task_id INTEGER, record TEXT NOT NULL);
             CREATE TABLE entries (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL,
                 head INTEGER, commit_seq INTEGER NOT NULL, record TEXT NOT NULL);
             INSERT INTO conversations (id, record) VALUES
                 (1, '{\"id\":1}'),
                 (2, '{\"id\":2,\"parent\":{\"conversationId\":1,\"at\":1}}');
             INSERT INTO entries (id, conversation_id, commit_seq, record) VALUES
                 (1, 1, 1, '{\"id\":1,\"conversationId\":1,\"kind\":\"user\"}'),
                 (2, 2, 2, '{\"id\":2,\"conversationId\":2,\"kind\":\"user\"}');",
        )
        .unwrap();
    (dir, root, db)
}

#[test]
fn a_pi_durable_entry_rewritten_in_place_is_one_new_observation() {
    let (_dir, root, db) = pi_durable_store();
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &root);
    Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE entries SET head = 1,
                 record = '{\"id\":1,\"conversationId\":1,\"kind\":\"user\",\"edited\":true}'
             WHERE id = 1",
            [],
        )
        .unwrap();
    let out = pass(&mut v, &root);
    assert_eq!(out.stats.inserted, 1, "{:?}", out.stats);
    assert_verifies(&v);
}

#[test]
fn a_pi_durable_fork_entry_read_in_a_later_batch_keeps_its_session() {
    let (_dir, root, _db) = pi_durable_store();
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    let out = ingest(
        &mut v,
        &IngestConfig {
            roots: vec![root],
            batch_size: 1,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let native: String = v
        .conn()
        .query_row(
            "SELECT s.native_session_id FROM events e
             JOIN sessions s ON s.id = e.session_id
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.coordinate LIKE 'entries:rowid:2:%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(native, "2", "the fork's entry landed in another session");
}

#[test]
fn every_sqlite_fixture_has_a_versioned_cursor() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/providers");
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    for provider in ["opencode", "hermes", "openclaw", "goose", "pi-durable"] {
        pass(&mut v, &fixtures.join(provider));
    }
    let unversioned = count(
        &v,
        "SELECT COUNT(*) FROM source_objects so
         WHERE so.kind = 'sqlite_db'
           AND NOT EXISTS (SELECT 1 FROM source_row_versions r WHERE r.source_id = so.id)",
    );
    assert_eq!(unversioned, 0);
}

#[test]
fn an_emptied_cursor_table_starts_a_new_generation() {
    let store = opencode_store(3);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    Connection::open(&store.db)
        .unwrap()
        .execute_batch(
            "DELETE FROM part; DELETE FROM message;
             INSERT INTO message (id, session_id, time_created, time_updated, data)
             VALUES ('m-new', 'ses', 1, 1, '{\"role\":\"user\"}');",
        )
        .unwrap();
    let out = pass(&mut v, &store.root);
    assert_eq!(count(&v, "SELECT MAX(generation) FROM source_objects"), 2);
    // The session and the new message, under the new generation.
    assert_eq!(out.stats.inserted, 2, "{:?}", out.stats);
    assert_verifies(&v);
}

#[test]
fn an_upgraded_vault_rereads_once_and_backfills_opencode_times_without_new_raws() {
    let store = opencode_store(10);
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    pass(&mut v, &store.root);
    let raws = count(&v, "SELECT COUNT(*) FROM raw_records");
    // What a vault written before row versions looks like: no versions, a
    // per-row sample in the cursor, and OpenCode rows with no times.
    v.conn()
        .execute_batch(
            "DELETE FROM source_row_versions;
             UPDATE events SET occurred_at = NULL;
             UPDATE sessions SET started_at = NULL;
             UPDATE source_cursors SET content_fingerprint =
                 replace(content_fingerprint, '#sq:1', '#rs:part@1:00ff#sq:1');",
        )
        .unwrap();
    Connection::open(&store.db)
        .unwrap()
        .execute_batch("CREATE TABLE kv (k TEXT);")
        .unwrap();
    let upgraded = pass(&mut v, &store.root);
    assert_eq!(upgraded.stats.inserted, 0, "{:?}", upgraded.stats);
    assert_eq!(count(&v, "SELECT COUNT(*) FROM raw_records"), raws);
    assert_eq!(
        count(&v, "SELECT COUNT(*) FROM events WHERE occurred_at IS NULL"),
        0
    );
    assert_eq!(
        count(&v, "SELECT COUNT(*) FROM sessions WHERE started_at IS NULL"),
        0
    );
    assert_eq!(
        count(
            &v,
            "SELECT COUNT(*) FROM source_cursors WHERE content_fingerprint LIKE '%#rs:%'"
        ),
        0
    );
    Connection::open(&store.db)
        .unwrap()
        .execute_batch("INSERT INTO kv VALUES ('x');")
        .unwrap();
    assert_eq!(pass(&mut v, &store.root).stats.observed, 0);
    assert_verifies(&v);
}
