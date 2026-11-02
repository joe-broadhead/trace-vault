//! Preview and `enrollment` only read the vault, and never take `vault.lock`.

use std::path::PathBuf;
use std::process::Command;

fn copy_pi(home: &std::path::Path) {
    let dest_dir = home.join(".pi");
    std::fs::create_dir_all(&dest_dir).unwrap();
    let src =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/providers/pi/session.jsonl");
    std::fs::copy(&src, dest_dir.join("session.jsonl")).unwrap();
}

#[test]
fn preview_runs_while_a_writer_holds_the_lock_and_writes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let hold = tv_store::Vault::init(vault.path()).unwrap();
    let bin = env!("CARGO_BIN_EXE_trace-vault");
    // `enrollment` reaches the policy check: this vault was never enrolled.
    for (cmd, code, said) in [
        ("enroll", 0, "enroll dry-run"),
        ("enrollment", 1, "not enrolled"),
    ] {
        let output = Command::new(bin)
            .current_dir(vault.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("TRACE_VAULT_DIR", vault.path())
            .arg("--vault")
            .arg(vault.path())
            .args(["--lock-timeout", "0"])
            .arg(cmd)
            .output()
            .unwrap();
        let rendered = format!(
            "cmd={cmd} status={:?}\nstdout={}\nstderr={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{rendered}");
        assert!(rendered.contains(said), "{rendered}");
        assert!(!rendered.contains("event=lock_busy"), "{rendered}");
        assert!(!vault.path().join("enrollment.json").exists(), "{rendered}");
    }
    drop(hold);

    let empty = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    copy_pi(home.path());
    let output = Command::new(bin)
        .current_dir(empty.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("TRACE_VAULT_DIR", empty.path())
        .arg("--vault")
        .arg(empty.path())
        .arg("enroll")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={stdout}\nstderr={stderr}"
    );
    assert!(
        stdout.contains("vault will be created on --commit"),
        "{stdout}"
    );
    assert!(!stdout.contains("hello fixture"), "{stdout}");
    assert!(!stderr.contains("hello fixture"), "{stderr}");
    assert!(!empty.path().join("vault.sqlite3").exists());
    assert!(!empty.path().join("vault.lock").exists());
    assert!(!empty.path().join("enrollment.json").exists());
    if let Ok(real_home) = std::env::var("HOME") {
        if std::path::Path::new(&real_home) != home.path() {
            assert!(!stdout.contains(&real_home), "{stdout}");
            assert!(!stderr.contains(&real_home), "{stderr}");
        }
    }
}
