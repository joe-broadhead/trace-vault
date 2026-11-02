//! Lock model end to end: read commands never take `vault.lock`, write
//! commands wait for it and then exit 75, and `context-pack --refresh` falls
//! back to the data already in the vault.
//!
//! The test process holds the writer lock, so every CLI child is a second
//! process contending for it.

use std::path::PathBuf;
use std::process::{Command, Output};

const BUSY: i32 = 75;

struct Fixture {
    home: tempfile::TempDir,
    vault: tempfile::TempDir,
}

impl Fixture {
    /// A vault with the pi fixture already ingested.
    fn ingested() -> Self {
        let fixture = Self {
            home: tempfile::tempdir().unwrap(),
            vault: tempfile::tempdir().unwrap(),
        };
        let sessions = fixture.pi_root().join("agent/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/providers/pi/session.jsonl"),
            sessions.join("session.jsonl"),
        )
        .unwrap();
        let root = fixture.pi_root();
        let out = fixture.run(&["ingest", "--root", root.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{}", render(&out));
        fixture
    }

    fn pi_root(&self) -> PathBuf {
        self.home.path().join(".pi")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_trace-vault"));
        cmd.current_dir(self.vault.path())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env_remove("TRACE_VAULT_DIR")
            .arg("--vault")
            .arg(self.vault.path())
            .args(args);
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn hold_lock(&self) -> tv_store::Vault {
        tv_store::Vault::open(self.vault.path()).unwrap()
    }
}

fn render(out: &Output) -> String {
    format!(
        "status={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_pack(out: &Output) {
    let pack: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|err| panic!("stdout is not a pack: {err}\n{}", render(out)));
    assert_eq!(
        pack["origin"]["segments"][0]["native_session_id"],
        "sess-pi-1",
        "{}",
        render(out)
    );
}

#[test]
fn read_commands_succeed_while_another_process_holds_the_lock() {
    let fx = Fixture::ingested();
    let export = tempfile::tempdir().unwrap();
    let export_dir = export.path().join("bundle");
    let _writer = fx.hold_lock();

    for args in [
        vec!["status"],
        vec!["status", "--exact"],
        vec!["sessions"],
        vec!["search", "hello"],
        vec!["usage"],
        vec!["files"],
        vec!["repositories"],
        vec!["tombstones"],
        vec!["config"],
        vec!["doctor"],
        vec!["rebuild", "--dry-run"],
        vec!["gc", "--dry-run"],
        vec!["retention", "--dry-run"],
        vec!["encrypt-key", "--status"],
        vec!["export", "--out", export_dir.to_str().unwrap()],
    ] {
        let mut full = vec!["--lock-timeout", "0"];
        full.extend(&args);
        let out = fx.run(&full);
        assert_eq!(out.status.code(), Some(0), "{args:?}\n{}", render(&out));
    }

    let out = fx.run(&["--lock-timeout", "0", "verify"]);
    assert!(
        matches!(out.status.code(), Some(0 | 2)),
        "verify must not need the lock\n{}",
        render(&out)
    );

    let out = fx.run(&[
        "--lock-timeout",
        "0",
        "context-pack",
        "--native-session",
        "pi:sess-pi-1",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert_pack(&out);

    let doctor = fx.run(&["--json", "doctor"]);
    let text = String::from_utf8_lossy(&doctor.stdout);
    assert!(text.contains("vault_ok"), "{}", render(&doctor));
}

#[test]
fn write_commands_exit_busy_while_another_process_holds_the_lock() {
    let fx = Fixture::ingested();
    let root = fx.pi_root();
    let scratch = tempfile::tempdir().unwrap();
    let key = scratch.path().join("vault.key");
    let _writer = fx.hold_lock();
    for args in [
        vec!["ingest", "--root", root.to_str().unwrap()],
        vec!["sync"],
        vec!["watch", "--once"],
        vec!["rebuild"],
        vec!["config", "--set", "k", "--value", "v"],
        vec!["tombstones", "--purge-expired"],
        vec!["gc"],
        vec!["retention"],
        vec!["backup", "--out", scratch.path().to_str().unwrap()],
        vec!["encrypt-key"],
        vec!["encrypt-key", "--key-file", key.to_str().unwrap()],
        vec!["encrypt-key", "--reencrypt"],
    ] {
        let mut full = vec!["--lock-timeout", "0"];
        full.extend(&args);
        let out = fx.run(&full);
        assert_eq!(out.status.code(), Some(BUSY), "{args:?}\n{}", render(&out));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("vault is busy"), "{args:?}\n{stderr}");
        assert!(stderr.contains("--lock-timeout"), "{args:?}\n{stderr}");
    }
}

/// `restore` never opens `--vault`: it neither creates a missing one nor
/// waits for a sync writing to it. Only an existing `--to` is locked, so a
/// writer there still makes it busy, and with nothing else held it can
/// replace the very vault `--vault` names.
#[test]
fn restore_neither_creates_nor_waits_for_the_vault_it_runs_from() {
    let fx = Fixture::ingested();
    let scratch = tempfile::tempdir().unwrap();
    let out = fx.run(&[
        "--json",
        "backup",
        "--out",
        scratch.path().join("bak").to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let backup = report["path"].as_str().unwrap().to_string();
    let restored = scratch.path().join("restored");
    let missing = scratch.path().join("no-vault-here");
    let cli = |vault: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_trace-vault"))
            .env("HOME", fx.home.path())
            .env("USERPROFILE", fx.home.path())
            .env_remove("TRACE_VAULT_DIR")
            .env_remove("TRACE_VAULT_KEY_FILE")
            .args(["--lock-timeout", "0", "--vault"])
            .arg(vault)
            .args(args)
            .output()
            .unwrap()
    };
    let restore = |vault: &std::path::Path, to: &std::path::Path| {
        cli(
            vault,
            &["restore", "--from", &backup, "--to", to.to_str().unwrap()],
        )
    };

    let writer = fx.hold_lock();
    let out = restore(fx.vault.path(), &restored);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    let out = restore(&missing, &scratch.path().join("restored-2"));
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert!(!missing.exists(), "restore must not create --vault");

    let out = restore(&missing, fx.vault.path());
    assert_eq!(out.status.code(), Some(BUSY), "{}", render(&out));
    drop(writer);

    let out = restore(&restored, &restored);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    let kept = std::fs::read_dir(scratch.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("restored.pre-restore-")
        })
        .count();
    assert_eq!(kept, 1, "the replaced vault is kept beside it");
    let out = cli(&restored, &["verify"]);
    assert!(matches!(out.status.code(), Some(0 | 2)), "{}", render(&out));
}

#[test]
fn write_command_waits_for_the_lock_holder() {
    let fx = Fixture::ingested();
    let writer = fx.hold_lock();
    let child = fx
        .command(&[
            "--lock-timeout",
            "120",
            "config",
            "--set",
            "k",
            "--value",
            "v",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(writer);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    let get = fx.run(&["config", "--get", "k"]);
    assert!(
        String::from_utf8_lossy(&get.stdout).contains("k=v"),
        "{}",
        render(&get)
    );
}

#[test]
fn context_pack_refresh_builds_the_pack_when_the_vault_is_busy() {
    let fx = Fixture::ingested();
    let _writer = fx.hold_lock();
    let out = fx.run(&[
        "--lock-timeout",
        "0",
        "context-pack",
        "--refresh",
        "--native-session",
        "pi:sess-pi-1",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert_pack(&out);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("warn: refresh skipped"), "{stderr}");
    assert!(stderr.contains("vault is busy"), "{stderr}");
}

/// A refresh that fails for a reason other than a busy lock (here the
/// writer open cannot create `vault.lock`) is a warning too. Per-source ingest
/// errors were already warnings; this is the path that used to exit 1.
#[test]
fn context_pack_refresh_builds_the_pack_when_the_refresh_fails() {
    let fx = Fixture::ingested();
    let lock = fx.vault.path().join("vault.lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    let out = fx.run(&[
        "context-pack",
        "--refresh",
        "--native-session",
        "pi:sess-pi-1",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert_pack(&out);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("warn: refresh skipped"), "{stderr}");

    // Without --refresh nothing needs vault.lock at all.
    let out = fx.run(&["context-pack", "--native-session", "pi:sess-pi-1"]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert_pack(&out);
}

#[test]
fn read_command_on_a_missing_vault_says_how_to_create_one() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let missing = vault.path().join("nope");
    let out = Command::new(env!("CARGO_BIN_EXE_trace-vault"))
        .env("HOME", home.path())
        .env_remove("TRACE_VAULT_DIR")
        .arg("--vault")
        .arg(&missing)
        .arg("sessions")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", render(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("trace-vault init"),
        "{}",
        render(&out)
    );
    assert!(!missing.exists(), "a read must not create the vault");
}

/// A read command never migrates on its read-only handle. On a vault from an
/// older build it upgrades the schema once through a writer open, which waits
/// for the lock like any write.
#[test]
fn read_command_upgrades_an_older_schema_once() {
    let fx = Fixture::ingested();
    let older = tv_domain::SCHEMA_USER_VERSION - 1;
    {
        let writer = fx.hold_lock();
        // Undo the newest migration (it adds the sealed-payload flags) as well
        // as the version, so the upgrade below has something real to apply.
        writer
            .conn()
            .execute_batch(&format!(
                "ALTER TABLE events DROP COLUMN payload_sealed;
                 ALTER TABLE tool_executions DROP COLUMN metadata_sealed;
                 PRAGMA user_version = {older};"
            ))
            .unwrap();
        let out = fx.run(&["--lock-timeout", "0", "sessions"]);
        assert_eq!(out.status.code(), Some(BUSY), "{}", render(&out));
        for args in [["enrollment"].as_slice(), &["enroll"]] {
            let mut full = vec!["--lock-timeout", "0"];
            full.extend(args);
            let out = fx.run(&full);
            assert_eq!(out.status.code(), Some(BUSY), "{args:?}\n{}", render(&out));
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("schema upgrade"), "{args:?}\n{stderr}");
            assert!(stderr.contains("--lock-timeout"), "{args:?}\n{stderr}");
        }
    }
    assert!(matches!(
        tv_store::Vault::open_read_only(fx.vault.path()),
        Err(tv_store::vault::StoreError::SchemaUpgradeRequired { .. })
    ));

    let out = fx.run(&["sessions"]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("sess-pi-1"),
        "{}",
        render(&out)
    );
    assert!(tv_store::Vault::open_read_only(fx.vault.path()).is_ok());
}
