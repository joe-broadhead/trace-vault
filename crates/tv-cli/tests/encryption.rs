//! `TRACE_VAULT_KEY_FILE` is an explicit, fingerprint-checked override: a key
//! that does not match the vault's pin fails closed instead of silently
//! replacing the configured key.

use std::path::Path;
use std::process::{Command, Output};

fn trace_vault(vault: &Path, home: &Path, key_env: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_trace-vault"));
    cmd.current_dir(vault)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("TRACE_VAULT_KEY_FILE")
        .arg("--vault")
        .arg(vault)
        .args(args);
    if let Some(k) = key_env {
        cmd.env("TRACE_VAULT_KEY_FILE", k);
    }
    cmd.output().unwrap()
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "not JSON ({e}): {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn key_file_override_is_fingerprint_checked() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let keys = tempfile::tempdir().unwrap();
    let good = keys.path().join("good.key");
    let out = trace_vault(
        vault.path(),
        home.path(),
        None,
        &[
            "--json",
            "encrypt-key",
            "--key-file",
            good.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let enabled = json(&out);
    assert_eq!(enabled["source"]["kind"], "file");
    assert!(
        !vault.path().join("keys").exists(),
        "no key inside the vault"
    );

    // The right key through the override: works, and the override is reported.
    let out = trace_vault(
        vault.path(),
        home.path(),
        Some(&good),
        &["--json", "encrypt-key", "--status"],
    );
    assert_eq!(out.status.code(), Some(0));
    let st = json(&out);
    assert_eq!(st["key_ok"], true);
    assert_eq!(st["key_origin"]["kind"], "env_override");
    assert!(st["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("TRACE_VAULT_KEY_FILE")));

    // A different key through the override fails closed.
    let wrong = keys.path().join("wrong.key");
    std::fs::write(&wrong, "11".repeat(32)).unwrap();
    let out = trace_vault(
        vault.path(),
        home.path(),
        Some(&wrong),
        &["--json", "encrypt-key", "--status"],
    );
    assert_eq!(out.status.code(), Some(3));
    let st = json(&out);
    assert_eq!(st["key_ok"], false);
    assert!(st["key_error"]
        .as_str()
        .unwrap()
        .contains("encryption key mismatch"));

    // Ingest refuses to write anything with the wrong key.
    let root = home.path().join("claude-home");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("session.jsonl"),
        "{\"type\":\"user\",\"sessionId\":\"s1\",\"uuid\":\"u1\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
    )
    .unwrap();
    let out = trace_vault(
        vault.path(),
        home.path(),
        Some(&wrong),
        &[
            "ingest",
            "--root",
            root.to_str().unwrap(),
            "--provider",
            "claude-code",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("encryption key mismatch"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = tv_store::Vault::open(vault.path()).unwrap();
    let raws: i64 = v
        .conn()
        .query_row("SELECT COUNT(*) FROM raw_records", [], |r| r.get(0))
        .unwrap();
    assert_eq!(raws, 0);
}

#[test]
fn existing_in_vault_key_moves_out_of_the_vault() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let keys = tempfile::tempdir().unwrap();
    let out = trace_vault(vault.path(), home.path(), None, &["--json", "encrypt-key"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fp = json(&out)["key_fingerprint"].as_str().unwrap().to_string();
    assert!(vault.path().join("keys/master.key").exists());

    let dest = keys.path().join("moved.key");
    let out = trace_vault(
        vault.path(),
        home.path(),
        None,
        &[
            "--json",
            "encrypt-key",
            "--key-file",
            dest.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let moved = json(&out);
    assert_eq!(moved["key_fingerprint"], fp.as_str());
    assert_eq!(moved["removed_in_vault_key"], true);
    assert!(!vault.path().join("keys/master.key").exists());

    let out = trace_vault(
        vault.path(),
        home.path(),
        None,
        &["--json", "encrypt-key", "--status"],
    );
    assert_eq!(out.status.code(), Some(0));
    let st = json(&out);
    assert_eq!(st["source"]["kind"], "file");
    assert_eq!(st["key_fingerprint"], fp.as_str());
}
