//! CLI surface: switchable defaults, NDJSON, help text, and exit codes.

use std::path::{Path, PathBuf};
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

/// Every `TRACE_VAULT_*` name in production code is documented in the man
/// page, so no env var is hidden (AGENTS.md).
#[test]
fn every_trace_vault_env_var_is_documented() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let man = std::fs::read_to_string(crates.join("../docs/man/trace-vault.1.md")).unwrap();
    let mut names = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(&crates).unwrap() {
        collect_env_names(&entry.unwrap().path().join("src"), &mut names);
    }
    assert!(names.contains("TRACE_VAULT_DIR"), "{names:?}");
    let missing: Vec<_> = names.iter().filter(|name| !man.contains(*name)).collect();
    assert!(missing.is_empty(), "undocumented env vars: {missing:?}");
}

fn collect_env_names(dir: &Path, names: &mut std::collections::BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_env_names(&path, names);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut rest = text.as_str();
            while let Some(at) = rest.find("TRACE_VAULT_") {
                let tail = &rest[at..];
                let end = tail
                    .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                    .unwrap_or(tail.len());
                names.insert(tail[..end].to_string());
                rest = &tail[end..];
            }
        }
    }
}
