//! Enrolled ingests write evidence without appending installation roots.

use std::path::{Path, PathBuf};
use tv_ingest::{ingest, refresh_roots, IngestConfig, IngestOutcome};
use tv_store::Vault;

fn must<T, E: std::fmt::Display>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("{what}: {err}"),
    }
}

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers")
        .join(rel)
}

fn copy_fixture_root(home: &Path, dir_name: &str, fixture_rel: &str) -> PathBuf {
    let src = fixture(fixture_rel);
    let dest_dir = home.join(dir_name);
    std::fs::create_dir_all(&dest_dir).expect("fixture dir");
    let dest = dest_dir.join(src.file_name().expect("fixture file name"));
    std::fs::copy(&src, &dest).expect("copy fixture");
    dest_dir
}

fn ingest_roots(vault: &mut Vault, roots: Vec<PathBuf>, record_roots: bool) -> IngestOutcome {
    let cfg = IngestConfig {
        roots,
        record_roots,
        ..IngestConfig::default()
    };
    must(ingest(vault, &cfg), "ingest")
}

fn installation_row(vault: &Vault) -> (String, String) {
    must(
        vault.conn().query_row(
            "SELECT fingerprint, roots_json FROM installations",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ),
        "installation row",
    )
}

fn count(vault: &Vault, sql: &str) -> i64 {
    must(vault.conn().query_row(sql, [], |row| row.get(0)), "count")
}

fn cursor_positions(vault: &Vault) -> Vec<String> {
    let mut stmt = vault
        .conn()
        .prepare("SELECT position FROM source_cursors ORDER BY source_id")
        .expect("prepare cursors");
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query cursors");
    rows.map(|row| row.expect("cursor position")).collect()
}

fn turn_ids(vault: &Vault) -> Vec<String> {
    let mut stmt = vault
        .conn()
        .prepare("SELECT id FROM turns ORDER BY id")
        .expect("prepare turns");
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query turns");
    rows.map(|row| row.expect("turn id")).collect()
}

#[test]
fn enrolled_ingest_does_not_append_installation_roots() {
    let home = tempfile::tempdir().expect("home");
    let pi = copy_fixture_root(home.path(), ".pi/agent/sessions", "pi/session.jsonl");
    let claude = copy_fixture_root(home.path(), ".claude/projects", "claude-code/session.jsonl");
    let dir = tempfile::tempdir().expect("vault");
    let mut vault = must(Vault::init(dir.path()), "init vault");

    let first = ingest_roots(&mut vault, vec![pi.clone()], false);
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    assert!(first.stats.inserted > 0, "pi fixture inserted nothing");
    let (fingerprint, roots_json) = installation_row(&vault);
    assert_eq!(roots_json, "[]");

    let second = ingest_roots(&mut vault, vec![claude.clone()], false);
    assert!(second.errors.is_empty(), "{:?}", second.errors);
    assert!(second.stats.inserted > 0, "claude fixture inserted nothing");
    let (fingerprint_after, roots_after) = installation_row(&vault);
    assert_eq!(fingerprint_after, fingerprint);
    assert_eq!(roots_after, "[]");

    let known = must(vault.known_roots(), "known_roots");
    assert!(known.is_empty(), "enrolled roots were recorded: {known:?}");
    let refreshed = refresh_roots(home.path(), &["pi"], &known);
    assert!(
        refreshed.iter().any(|path| path == &pi),
        "pi conventional root missing: {refreshed:?}"
    );
    assert!(
        refreshed
            .iter()
            .all(|path| path != &claude && !path.starts_with(&claude)),
        "pi refresh returned the claude fixture: {refreshed:?}"
    );
    let positions = cursor_positions(&vault);
    assert_eq!(positions.len(), 2, "both sources should advance a cursor");
    assert!(
        positions.iter().all(|position| position != "0"),
        "cursors did not advance: {positions:?}"
    );
}

#[test]
fn second_vault_open_succeeds_between_enrolled_roots() {
    let home = tempfile::tempdir().expect("home");
    let pi = copy_fixture_root(home.path(), ".pi/agent/sessions", "pi/session.jsonl");
    let claude = copy_fixture_root(home.path(), ".claude/projects", "claude-code/session.jsonl");
    let dir = tempfile::tempdir().expect("vault");
    let vault_path = dir.path().to_path_buf();

    let mut vault = must(Vault::init(&vault_path), "init vault");
    let first = ingest_roots(&mut vault, vec![pi], false);
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    drop(vault);

    let mut vault = must(
        Vault::open(&vault_path),
        "second open before the next enrolled root",
    );
    let second = ingest_roots(&mut vault, vec![claude], false);
    assert!(second.errors.is_empty(), "{:?}", second.errors);
    assert!(second.stats.inserted > 0, "second root inserted nothing");
    let known = must(vault.known_roots(), "known_roots");
    assert!(known.is_empty(), "{known:?}");
}

#[test]
fn derived_rebuild_runs_at_most_once_per_pass() {
    let home = tempfile::tempdir().expect("home");
    let pi = copy_fixture_root(home.path(), ".pi/agent/sessions", "pi/session.jsonl");
    let claude = copy_fixture_root(home.path(), ".claude/projects", "claude-code/session.jsonl");
    let dir = tempfile::tempdir().expect("vault");
    let mut vault = must(Vault::init(dir.path()), "init vault");
    assert!(!must(vault.has_derivation(), "has_derivation"));

    // `ingest` has no rebuild flag. It does not derive; the caller does, once.
    let first = ingest_roots(&mut vault, vec![pi.clone()], false);
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    assert!(first.stats.inserted > 0);
    assert!(!must(vault.has_derivation(), "has_derivation after pi"));

    let second = ingest_roots(&mut vault, vec![claude.clone()], false);
    assert!(second.errors.is_empty(), "{:?}", second.errors);
    assert!(second.stats.inserted > 0);
    assert!(!must(vault.has_derivation(), "has_derivation after claude"));
    assert_eq!(
        count(
            &vault,
            "SELECT COUNT(*) FROM derivation_runs WHERE status = 'completed'"
        ),
        0
    );

    let derived = must(vault.rebuild_derived(), "rebuild_derived");
    assert!(
        derived.turns > 0,
        "one rebuild produced no turns: {derived:?}"
    );
    assert!(must(vault.has_derivation(), "has_derivation after rebuild"));
    let turns = turn_ids(&vault);
    assert!(!turns.is_empty());
    assert_eq!(
        count(
            &vault,
            "SELECT COUNT(*) FROM derivation_runs WHERE status = 'completed'"
        ),
        1
    );

    let positions = cursor_positions(&vault);
    let again_pi = ingest_roots(&mut vault, vec![pi], false);
    let again_claude = ingest_roots(&mut vault, vec![claude], false);
    assert!(again_pi.errors.is_empty(), "{:?}", again_pi.errors);
    assert!(again_claude.errors.is_empty(), "{:?}", again_claude.errors);
    assert_eq!(again_pi.stats.inserted, 0);
    assert_eq!(again_claude.stats.inserted, 0);
    assert_eq!(cursor_positions(&vault), positions);
    assert_eq!(turn_ids(&vault), turns);
    assert!(must(
        vault.has_derivation(),
        "has_derivation after no-insert pass"
    ));
    assert_eq!(
        count(
            &vault,
            "SELECT COUNT(*) FROM derivation_runs WHERE status = 'completed'"
        ),
        1,
        "a pass that inserts nothing must not rebuild again"
    );
}

#[test]
fn one_root_snapshot_error_does_not_drop_the_other() {
    let home = tempfile::tempdir().expect("home");
    let pi = copy_fixture_root(home.path(), ".pi/agent/sessions", "pi/session.jsonl");
    let bad_dir = home.path().join("bad-sqlite");
    std::fs::create_dir_all(bad_dir.join("opencode")).expect("bad dir");
    std::fs::write(
        bad_dir.join("opencode/not-a-db.db"),
        b"this is not a sqlite database",
    )
    .expect("bad sqlite");

    let dir = tempfile::tempdir().expect("vault");
    let mut vault = must(Vault::init(dir.path()), "init");
    // fail_fast stays false. A snapshot error is `Ok` with `errors`, and the
    // other root still commits. No new error type.
    let outcome = ingest_roots(&mut vault, vec![bad_dir, pi], false);
    assert!(
        outcome
            .errors
            .iter()
            .any(|err| err.starts_with("snapshot ") && err.contains("not-a-db.db")),
        "expected the existing snapshot error, got {:?}",
        outcome.errors
    );
    assert!(
        outcome.stats.inserted > 0,
        "the other root was dropped: inserted={} errors={:?}",
        outcome.stats.inserted,
        outcome.errors
    );
    let pi_sources = count(
        &vault,
        "SELECT COUNT(*) FROM source_objects WHERE path LIKE '%.jsonl'",
    );
    assert!(pi_sources >= 1, "pi source was not committed");
}

#[test]
fn recording_ingest_puts_the_root_in_known_roots() {
    let home = tempfile::tempdir().expect("home");
    let pi = copy_fixture_root(home.path(), ".pi/agent/sessions", "pi/session.jsonl");
    let claude = copy_fixture_root(home.path(), ".claude/projects", "claude-code/session.jsonl");
    let dir = tempfile::tempdir().expect("vault");
    let mut vault = must(Vault::init(dir.path()), "init vault");

    let cfg = IngestConfig {
        roots: vec![pi.clone()],
        ..IngestConfig::default()
    };
    assert!(cfg.record_roots);
    let recorded = must(ingest(&mut vault, &cfg), "recording ingest");
    assert!(recorded.errors.is_empty(), "{:?}", recorded.errors);
    assert!(recorded.stats.inserted > 0);
    let known = must(vault.known_roots(), "known_roots");
    assert_eq!(known, vec![pi.clone()]);
    let (fingerprint, roots_json) = installation_row(&vault);
    let stored: Vec<PathBuf> = serde_json::from_str(&roots_json).expect("roots_json");
    assert_eq!(stored, vec![pi.clone()]);

    let enrolled = ingest_roots(&mut vault, vec![claude.clone()], false);
    assert!(enrolled.errors.is_empty(), "{:?}", enrolled.errors);
    assert!(
        enrolled.stats.inserted > 0,
        "enrolled root inserted nothing"
    );
    let (fingerprint_after, roots_after) = installation_row(&vault);
    assert_eq!(fingerprint_after, fingerprint);
    assert_eq!(roots_after, roots_json);
    let known = must(vault.known_roots(), "known_roots after enrolled");
    assert_eq!(known, vec![pi]);
    let refreshed = refresh_roots(home.path(), &["pi"], &known);
    assert!(
        refreshed
            .iter()
            .all(|path| path != &claude && !path.starts_with(&claude)),
        "recorded pi refresh returned the claude fixture: {refreshed:?}"
    );
}
