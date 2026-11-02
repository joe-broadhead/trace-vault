//! SQLite adapters carry the provider's own clocks into sessions and events.
//!
//! OpenCode stores unix milliseconds. Without them every OpenCode session had
//! no time, so `sessions` and `opencode:latest` fell back to the session id.

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use tv_adapters::providers::common::session_id;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

const INSTALL: &str = "inst-fixed";
/// 2026-01-01T00:00:00Z in unix milliseconds.
const T0: i64 = 1_767_225_600_000;

fn opencode_db(root: &Path) -> PathBuf {
    let dir = root.join("opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("opencode.db");
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, directory TEXT,
                 time_created INTEGER, time_updated INTEGER, version TEXT, share_url TEXT, revert TEXT);
             CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT,
                 time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT,
                 time_created INTEGER, time_updated INTEGER, data TEXT);",
        )
        .unwrap();
    db
}

fn add_session(db: &Path, native: &str, at: i64) {
    let c = Connection::open(db).unwrap();
    c.execute(
        "INSERT INTO session (id, title, time_created, time_updated) VALUES (?1, 't', ?2, ?2)",
        rusqlite::params![native, at],
    )
    .unwrap();
    let msg = format!("{native}-m");
    c.execute(
        "INSERT INTO message (id, session_id, time_created, time_updated, data)
         VALUES (?1, ?2, ?3, ?3, '{\"role\":\"user\"}')",
        rusqlite::params![msg, native, at + 1],
    )
    .unwrap();
    c.execute(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data)
         VALUES (?1, ?2, ?3, ?4, ?4, '{\"type\":\"text\",\"text\":\"hi\"}')",
        rusqlite::params![format!("{native}-p"), msg, native, at + 2],
    )
    .unwrap();
}

fn vault_with_fixed_install(dir: &Path) -> Vault {
    let v = Vault::init(dir).unwrap();
    v.set_config("install_uuid", INSTALL).unwrap();
    v
}

fn ingest_root(v: &mut Vault, root: &Path) {
    let out = ingest(
        v,
        &IngestConfig {
            roots: vec![std::fs::canonicalize(root).unwrap()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
}

/// Three native ids, oldest first, where the newest session's vault id sorts
/// between the other two. Ordering by id in either direction then picks a
/// session that is not the newest.
fn ids_with_newest_in_the_middle() -> [String; 3] {
    let sid = |n: &str| session_id(INSTALL, "opencode", n);
    for i in 0..64 {
        let ids = [
            format!("ses_old_{i}"),
            format!("ses_mid_{i}"),
            format!("ses_new_{i}"),
        ];
        let (lo, hi) = (
            sid(&ids[0]).min(sid(&ids[1])),
            sid(&ids[0]).max(sid(&ids[1])),
        );
        if lo < sid(&ids[2]) && sid(&ids[2]) < hi {
            return ids;
        }
    }
    unreachable!("64 hash triples never put the newest id in the middle");
}

#[test]
fn opencode_sessions_events_and_parts_carry_rfc3339_times() {
    let src = tempdir().unwrap();
    let db = opencode_db(src.path());
    add_session(&db, "ses_a", T0);
    let vault_dir = tempdir().unwrap();
    let mut v = vault_with_fixed_install(vault_dir.path());
    ingest_root(&mut v, src.path());

    let started: Option<String> = v
        .conn()
        .query_row(
            "SELECT started_at FROM sessions WHERE native_session_id='ses_a'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(started.as_deref(), Some("2026-01-01T00:00:00.000Z"));
    let mut stmt = v
        .conn()
        .prepare("SELECT event_type, occurred_at FROM events ORDER BY event_type")
        .unwrap();
    let events: Vec<(String, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(
        events,
        [
            ("message".into(), Some("2026-01-01T00:00:00.001Z".into())),
            ("part".into(), Some("2026-01-01T00:00:00.002Z".into())),
        ]
    );
}

#[test]
fn opencode_latest_is_the_newest_session_not_the_highest_id() {
    let [older, middle, newest] = ids_with_newest_in_the_middle();
    let src = tempdir().unwrap();
    let db = opencode_db(src.path());
    // The newest session is written first, so rowid order is wrong too.
    add_session(&db, &newest, T0 + 120_000);
    add_session(&db, &older, T0);
    add_session(&db, &middle, T0 + 60_000);
    let vault_dir = tempdir().unwrap();
    let mut v = vault_with_fixed_install(vault_dir.path());
    ingest_root(&mut v, src.path());

    assert_eq!(
        v.latest_native_session("opencode").unwrap().as_deref(),
        Some(newest.as_str())
    );
    let listed: Vec<Option<String>> = v
        .list_sessions(10)
        .unwrap()
        .into_iter()
        .map(|s| s.native_session_id)
        .collect();
    assert_eq!(listed, [Some(newest), Some(middle), Some(older)]);
}

fn fixture(provider: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers")
        .join(provider)
}

fn session_times(v: &Vault, provider: &str) -> Vec<(Option<String>, Option<String>)> {
    let mut stmt = v
        .conn()
        .prepare("SELECT started_at, ended_at FROM sessions WHERE provider=?1 ORDER BY id")
        .unwrap();
    stmt.query_map([provider], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn hermes_goose_and_openclaw_sessions_carry_their_start_times() {
    let vault_dir = tempdir().unwrap();
    let mut v = vault_with_fixed_install(vault_dir.path());
    for provider in ["hermes", "goose", "openclaw"] {
        ingest_root(&mut v, &fixture(provider));
    }
    assert_eq!(
        session_times(&v, "hermes"),
        [(Some("2026-07-01T12:00:00Z".into()), None)]
    );
    assert_eq!(
        session_times(&v, "goose"),
        [(Some("2026-10-20T00:00:00Z".into()), None)]
    );
    // The SQLite session has a start; the JSONL transcript session does not.
    assert!(
        session_times(&v, "openclaw").contains(&(Some("2026-07-01T12:00:00Z".into()), None)),
        "{:?}",
        session_times(&v, "openclaw")
    );
    // Goose's fixture clock is in milliseconds.
    let goose_first: Option<String> = v
        .conn()
        .query_row(
            "SELECT MIN(e.occurred_at) FROM events e JOIN sessions s ON s.id = e.session_id
             WHERE s.provider = 'goose'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(goose_first.as_deref(), Some("2024-03-09T16:00:00.000Z"));
}
