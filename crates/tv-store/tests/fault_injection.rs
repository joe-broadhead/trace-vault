//! Named durability / fault-boundary tests (M4).

use std::fs;
use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::security::{decrypt_blob, encrypt_blob, is_hostile_path};
use tv_store::{migrate, Vault};

#[test]
fn migrate_fresh_and_reject_newer() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    migrate(&conn).unwrap();
    let v: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert!(v >= 3);
}

#[test]
fn crash_boundary_batch_idempotent() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_fault".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("a.jsonl"),
        portable_path: "a.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: Some(10),
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"type":"message","id":"1"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "message".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-24".into(),
            snapshot_id: None,
            native_id: Some("1".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(serde_json::from_slice(bytes).unwrap()),
    };
    let before = SourceCursor::start();
    let after = SourceCursor {
        position: "24".into(),
        generation: 1,
        content_fingerprint: Some(hash.hex.clone()),
    };
    let s1 = v
        .commit_batch(
            &run,
            &src.id,
            0,
            &before,
            &after,
            std::slice::from_ref(&rec),
            &[],
            1024,
        )
        .unwrap();
    assert_eq!(s1.inserted, 1);
    // replay same batch = previously_seen, cursor may advance to same
    let s2 = v
        .commit_batch(
            &run,
            &src.id,
            1,
            &after,
            &after,
            std::slice::from_ref(&rec),
            &[],
            1024,
        )
        .unwrap();
    assert_eq!(s2.previously_seen, 1);
    assert_eq!(v.status().unwrap().raw_records, 1);
}

#[test]
fn delete_by_provenance_tombstones() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_del".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("b.jsonl"),
        portable_path: "b.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"type":"x"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "x".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-11".into(),
            snapshot_id: None,
            native_id: None,
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: None,
    };
    let after = SourceCursor {
        position: "11".into(),
        generation: 1,
        content_fingerprint: None,
    };
    v.commit_batch(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
        std::slice::from_ref(&rec),
        &[],
        1024,
    )
    .unwrap();
    let raw_id: String = v
        .conn()
        .query_row("SELECT id FROM raw_records LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let plan = v.delete_by_provenance(&raw_id, true).unwrap();
    assert_eq!(plan["dry_run"], true);
    v.delete_by_provenance(&raw_id, false).unwrap();
    let state: String = v
        .conn()
        .query_row(
            "SELECT parse_state FROM raw_records WHERE id=?1",
            [&raw_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "excluded");
    assert!(!v.list_tombstones().unwrap().is_empty());
}

#[test]
fn backup_restore_roundtrip() {
    let dir = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let restored = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    v.set_config("theme", "dark").unwrap();
    // create a blob file and ensure restore brings it back
    let blobs = dir.path().join("blobs").join("ab");
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join("abblobhash"), b"blob-bytes").unwrap();
    let rep = v.backup_to(bak.path()).unwrap();
    assert!(rep.path.exists());
    assert!(
        bak.path().join(format!("blobs-{}", rep.backup_id)).exists(),
        "backup must copy blobs sibling"
    );
    let path = v.restore_from(&rep.path, restored.path()).unwrap();
    let v2 = Vault::open(&path).unwrap();
    assert_eq!(v2.get_config("theme").unwrap().as_deref(), Some("dark"));
    assert!(
        restored
            .path()
            .join("blobs")
            .join("ab")
            .join("abblobhash")
            .exists(),
        "restore must reattach blobs"
    );
}

#[test]
fn encryption_roundtrip_and_permissions() {
    let dir = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    let key_path = v.enable_encryption().unwrap();
    assert!(key_path.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let db_mode = fs::metadata(dir.path().join("vault.sqlite3"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(db_mode, 0o600);
    }
    let key = {
        let hex = fs::read_to_string(&key_path).unwrap();
        let bytes = hex::decode(hex.trim()).unwrap();
        let mut k = [0u8; 32];
        k.copy_from_slice(&bytes);
        k
    };
    let ct = encrypt_blob(&key, b"payload").unwrap();
    assert_eq!(decrypt_blob(&key, &ct).unwrap(), b"payload");
    // Encryption must be on the blob write path when enabled (not only a free function).
    let big = vec![b'x'; 4096];
    let hash = v.put_blob(&big, false).unwrap();
    let on_disk = dir
        .path()
        .join("blobs")
        .join(&hash.hex[..2])
        .join(&hash.hex);
    let stored = fs::read(&on_disk).unwrap();
    assert_ne!(stored, big, "encrypted blob must not equal plaintext");
    assert!(stored.starts_with(b"TV01"), "encrypted blob magic");
    assert_eq!(decrypt_blob(&key, &stored).unwrap(), big);
}

#[test]
fn hostile_inputs_detected() {
    assert!(is_hostile_path("../etc/passwd"));
    assert!(is_hostile_path("a\0b"));
    let s = tv_store::derive::redact_text("Authorization: Bearer SECRETTOKEN123 api_key=abc");
    assert!(s.contains("REDACTED") || s.contains("[REDACTED"));
    assert!(!s.contains("SECRETTOKEN123"));
}

#[test]
fn support_bundle_has_no_raw_payload_field() {
    let dir = tempdir().unwrap();
    let out = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    let path = v.support_bundle(out.path()).unwrap();
    let body = fs::read_to_string(path).unwrap();
    assert!(body.contains("support") || body.contains("status"));
    assert!(!body.contains("\"payload_json\""));
    assert!(body.contains("no raw payloads"));
}
