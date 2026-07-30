//! Atomic restore: staging verify-before-adopt.

use tempfile::tempdir;
use tv_store::Vault;

#[test]
fn restore_stages_verifies_and_adopts() {
    let src = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let dest_path = dest.path().join("restored");

    let v = Vault::init(src.path()).unwrap();
    v.set_config("theme", "atomic").unwrap();
    let rep = v.backup_to(bak.path()).unwrap();

    let path = v.restore_from(&rep.path, &dest_path).unwrap();
    assert_eq!(path, dest_path);
    assert!(dest_path.join("vault.sqlite3").exists());
    let v2 = Vault::open(&dest_path).unwrap();
    assert_eq!(v2.get_config("theme").unwrap().as_deref(), Some("atomic"));
    assert!(v2.verify().unwrap().ok);
}

#[test]
fn restore_rejects_corrupt_backup_without_adopting() {
    let src = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let dest_path = dest.path().join("should-not-exist-final");

    let v = Vault::init(src.path()).unwrap();
    let rep = v.backup_to(bak.path()).unwrap();
    // Corrupt the backup sqlite
    std::fs::write(&rep.path, b"not a sqlite database").unwrap();

    let err = v.restore_from(&rep.path, &dest_path);
    assert!(err.is_err(), "corrupt backup must fail");
    // Destination must not be a working vault
    assert!(
        !dest_path.join("vault.sqlite3").exists() || Vault::open(&dest_path).is_err(),
        "failed restore must not adopt corrupt vault"
    );
}
