//! CLI surface: switchable defaults, NDJSON, help text, and exit codes.

use std::path::PathBuf;
use std::process::{Command, Output};

/// A pi session with one file edit, ingested into a fresh vault.
struct Fixture {
    home: tempfile::TempDir,
    vault: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            home: tempfile::tempdir().unwrap(),
            vault: tempfile::tempdir().unwrap(),
        };
        let sessions = fixture.pi_root().join("agent/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let mut body = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/providers/pi/session.jsonl"),
        )
        .unwrap();
        body.push_str(
            "{\"type\":\"message\",\"id\":\"e9\",\"parentId\":\"e2\",\
             \"timestamp\":\"2026-07-01T12:00:09.000Z\",\"role\":\"toolResult\",\
             \"toolName\":\"edit\",\"content\":\"edited\",\"path\":\"src/lib.rs\",\
             \"sessionId\":\"sess-pi-1\"}\n",
        );
        std::fs::write(sessions.join("session.jsonl"), body).unwrap();
        fixture
    }

    fn ingested() -> Self {
        let fixture = Self::new();
        let root = fixture.pi_root();
        let out = fixture.run(&["ingest", "--root", root.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{}", render(&out));
        fixture
    }

    fn pi_root(&self) -> PathBuf {
        self.home.path().join(".pi")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_trace-vault"))
            .current_dir(self.vault.path())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env_remove("TRACE_VAULT_DIR")
            .arg("--vault")
            .arg(self.vault.path())
            .args(args)
            .output()
            .unwrap()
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

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|err| panic!("stdout is not JSON: {err}\n{}", render(out)))
}

#[test]
fn ingest_rebuild_can_be_turned_off() {
    let fx = Fixture::new();
    let root = fx.pi_root();
    let root = root.to_str().unwrap();

    let out = fx.run(&["--json", "ingest", "--root", root, "--no-rebuild"]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
    assert!(json(&out)["derived"].is_null(), "{}", render(&out));

    // The last of `--rebuild` / `--no-rebuild` wins; the default rebuilds.
    for args in [vec!["--no-rebuild", "--rebuild"], vec![]] {
        let mut full = vec!["--json", "ingest", "--root", root];
        full.extend(&args);
        let out = fx.run(&full);
        assert_eq!(out.status.code(), Some(0), "{args:?}\n{}", render(&out));
        assert!(
            json(&out)["derived"].is_object(),
            "{args:?}\n{}",
            render(&out)
        );
    }
}

#[test]
fn context_pack_file_effects_can_be_turned_off() {
    let fx = Fixture::ingested();
    let pack = |extra: &[&str]| {
        let mut args = vec!["context-pack", "--native-session", "pi:sess-pi-1"];
        args.extend(extra);
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(0), "{extra:?}\n{}", render(&out));
        json(&out)["working_state"]["files"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0)
    };
    assert_eq!(pack(&[]), 1, "file effects are on by default");
    assert_eq!(pack(&["--include-file-effects"]), 1);
    assert_eq!(pack(&["--no-file-effects"]), 0);
    assert_eq!(pack(&["--include-file-effects", "--no-file-effects"]), 0);
    assert_eq!(pack(&["--no-file-effects", "--include-file-effects"]), 1);
}

#[test]
fn ndjson_prints_one_compact_value_per_line() {
    let fx = Fixture::ingested();
    let listed = json(&fx.run(&["--json", "sessions"]));
    let want = listed.as_array().unwrap().len();
    assert!(want >= 1);

    for (args, lines) in [
        (vec!["--ndjson", "sessions"], want),
        (vec!["--ndjson", "adapters"], registry_len(&fx)),
        (vec!["--ndjson", "status"], 1),
    ] {
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(0), "{args:?}\n{}", render(&out));
        let text = String::from_utf8(out.stdout.clone()).unwrap();
        assert!(text.ends_with('\n'), "{args:?}: {text}");
        let rows: Vec<&str> = text.lines().collect();
        assert_eq!(rows.len(), lines, "{args:?}: {text}");
        for row in rows {
            let value: serde_json::Value = serde_json::from_str(row)
                .unwrap_or_else(|err| panic!("{args:?}: line is not JSON: {err}: {row}"));
            assert!(value.is_object(), "{args:?}: one object per line: {row}");
        }
    }
}

fn registry_len(fx: &Fixture) -> usize {
    json(&fx.run(&["--json", "adapters"]))
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn usage_errors_exit_64_and_help_exits_0() {
    let fx = Fixture::new();
    for args in [
        vec!["no-such-command"],
        vec!["--json", "--ndjson", "status"],
        vec!["ingest"],
        vec!["context-pack"],
        vec!["delete"],
        vec!["delete", "--raw-record-id", "a", "--source-id", "b"],
        vec!["config", "--set", "k"],
        vec!["status", "--no-such-flag"],
    ] {
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(64), "{args:?}\n{}", render(&out));
    }
    for args in [vec!["--help"], vec!["--version"], vec!["delete", "--help"]] {
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(0), "{args:?}\n{}", render(&out));
    }
}

#[test]
fn help_is_public_and_lists_the_exit_codes() {
    let fx = Fixture::new();
    let top = String::from_utf8(fx.run(&["--help"]).stdout).unwrap();
    assert!(!top.contains("M3"), "{top}");
    for needle in [
        "Exit codes:",
        "75  vault busy",
        "64  usage error",
        "--lock-timeout",
        "TRACE_VAULT_DIR",
    ] {
        assert!(top.contains(needle), "missing {needle:?}:\n{top}");
    }
    let delete = String::from_utf8(fx.run(&["delete", "--help"]).stdout).unwrap();
    assert!(!delete.contains("lift"), "{delete}");
}

#[test]
fn latest_with_no_ingested_session_exits_not_found() {
    let fx = Fixture::ingested();
    let out = fx.run(&["context-pack", "--native-session", "codex:latest"]);
    assert_eq!(out.status.code(), Some(5), "{}", render(&out));
    assert!(out.stdout.is_empty(), "{}", render(&out));
}

/// Unknown ids and missing paths fail with a message that says what to do,
/// and an I/O error names the path once.
#[test]
fn errors_say_what_to_do() {
    let fx = Fixture::ingested();
    let stderr = |out: &Output| String::from_utf8_lossy(&out.stderr).into_owned();

    let out = fx.run(&["lineage", "no-such-session"]);
    assert_eq!(out.status.code(), Some(5), "{}", render(&out));
    assert!(out.stdout.is_empty(), "{}", render(&out));

    let out = fx.run(&["delete", "--source-id", "src_none", "--dry-run"]);
    assert_eq!(out.status.code(), Some(1), "{}", render(&out));
    assert!(
        stderr(&out).contains("`trace-vault sessions`"),
        "{}",
        render(&out)
    );
    let out = fx.run(&["delete", "--raw-record-id", "raw_none", "--dry-run"]);
    assert_eq!(out.status.code(), Some(1), "{}", render(&out));
    assert!(stderr(&out).contains("lineage"), "{}", render(&out));

    let missing = fx.home.path().join("no-such-root");
    for cmd in ["ingest", "sync", "watch"] {
        let mut args = vec![cmd, "--root", missing.to_str().unwrap()];
        if cmd == "watch" {
            args.push("--once");
        }
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(1), "{cmd}\n{}", render(&out));
        assert!(
            stderr(&out).contains("--root does not exist"),
            "{cmd}\n{}",
            render(&out)
        );
    }

    let file = fx.home.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let target = file.join("backup");
    let out = fx.run(&["backup", "--out", target.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1), "{}", render(&out));
    let text = stderr(&out);
    assert!(text.contains(target.to_str().unwrap()), "{text}");
    assert_eq!(text.matches("os error").count(), 1, "{text}");
}

/// `delete --source-id` takes an id that `sessions` and `session` print.
#[test]
fn sessions_name_the_source_id_that_delete_takes() {
    let fx = Fixture::ingested();
    let listed = json(&fx.run(&["--json", "sessions"]));
    let source_id = listed[0]["source_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no source_id: {listed}"))
        .to_string();
    assert!(source_id.starts_with("src_"), "{listed}");
    assert!(listed[0]["source_path"]
        .as_str()
        .is_some_and(|p| p.ends_with("session.jsonl")));

    let one = json(&fx.run(&["--json", "session", "sess-pi-1"]));
    assert_eq!(one["source_id"], source_id.as_str(), "{one}");

    let text = String::from_utf8(fx.run(&["sessions"]).stdout).unwrap();
    assert!(text.contains(&format!("source_id={source_id}")), "{text}");
    assert!(text.contains("native=sess-pi-1 "), "{text}");

    let out = fx.run(&["--json", "delete", "--source-id", &source_id, "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", render(&out));
}

#[test]
fn status_exact_recounts_and_verify_full_runs_integrity_check() {
    let fx = Fixture::ingested();
    let cached = json(&fx.run(&["--json", "status"]));
    let exact = json(&fx.run(&["--json", "status", "--exact"]));
    assert_eq!(cached["raw_records"], exact["raw_records"]);
    assert!(exact["sources"].as_i64().unwrap() >= 1, "{exact}");

    let out = fx.run(&["--json", "verify", "--full"]);
    assert!(matches!(out.status.code(), Some(0 | 2)), "{}", render(&out));
    let report = json(&out);
    assert_eq!(report["integrity_check_ok"], true, "{report}");
}
