//! `context-pack --refresh-root` stays a short-circuit. It must not also
//! ingest the process home's provider stores or roots the vault already tracks.

use std::path::{Path, PathBuf};
use std::process::Command;

fn copy_fixture(rel: &str, dest: &Path) {
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel);
    std::fs::copy(&src, dest).unwrap_or_else(|err| {
        panic!("copy {} -> {}: {err}", src.display(), dest.display());
    });
}

#[test]
fn refresh_root_does_not_also_ingest_pi_or_known() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let pi_dir = home.path().join(".pi");
    copy_fixture(
        "providers/pi/session.jsonl",
        &pi_dir.join("agent/sessions/session.jsonl"),
    );
    copy_fixture(
        "providers/claude-code/session.jsonl",
        &other.path().join("claude/projects/session.jsonl"),
    );

    let output = Command::new(env!("CARGO_BIN_EXE_trace-vault"))
        .current_dir(vault.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("TRACE_VAULT_DIR", vault.path())
        .arg("--vault")
        .arg(vault.path())
        .args(["context-pack", "--refresh", "--refresh-root"])
        .arg(other.path())
        .args(["--native-session", "pi:sess-pi-1", "--format", "json"])
        .output()
        .unwrap();
    let rendered = format!(
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.status.code(),
        Some(5),
        "pi selector must miss when --refresh-root is the whole set\n{rendered}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("sess-pi-1"),
        "{rendered}"
    );

    let v = tv_store::Vault::open(vault.path()).unwrap_or_else(|err| {
        panic!("open vault: {err}\n{rendered}");
    });
    let sessions = v.list_sessions(50).unwrap();
    assert!(
        sessions.iter().any(|session| {
            session.provider == "claude-code"
                && session.native_session_id.as_deref() == Some("claude-sess-1")
        }),
        "refresh-root was not ingested: {sessions:?}\n{rendered}"
    );
    assert!(
        sessions.iter().all(|session| session.provider != "pi"),
        "fixture home .pi was ingested: {sessions:?}\n{rendered}"
    );
    let known = v.known_roots().unwrap();
    assert!(
        known.iter().any(|path| path == other.path()),
        "refresh-root was not recorded: {known:?}\n{rendered}"
    );
    assert!(
        known.iter().all(|path| !path.starts_with(home.path())),
        "refresh consulted the fixture home or known roots under it: {known:?}\n{rendered}"
    );
}
