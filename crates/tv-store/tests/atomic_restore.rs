//! Atomic restore: staging verify-before-adopt.

use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::Vault;

#[test]
fn restore_stages_verifies_and_adopts() {
    let src = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let dest_path = dest.path().join("restored");

    let v = Vault::init(src.path()).unwrap();
    v.set_config("theme", "atomic").unwrap();
    let rep = v.backup_to(bak.path(), Default::default()).unwrap();

    let restored = v
        .restore_from_with_reproject(&rep.path, &dest_path, |_| Ok(()))
        .unwrap();
    assert_eq!(restored.restored_to, dest_path);
    assert_eq!(restored.replaced_tree, None);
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
    let rep = v.backup_to(bak.path(), Default::default()).unwrap();
    // Corrupt the backup sqlite
    std::fs::write(&rep.path, b"not a sqlite database").unwrap();

    let err = v.restore_from_with_reproject(&rep.path, &dest_path, |_| Ok(()));
    assert!(err.is_err(), "corrupt backup must fail");
    // Destination must not be a working vault
    assert!(
        !dest_path.join("vault.sqlite3").exists() || Vault::open(&dest_path).is_err(),
        "failed restore must not adopt corrupt vault"
    );
}

/// Live agent traces often have open tool calls (call without result). That is
/// incompleteness, not corruption — verify stays ok and restore must still adopt.
#[test]
fn open_tool_half_is_incompleteness_not_verify_or_restore_failure() {
    let src = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let dest_path = dest.path().join("restored-open-tool");

    let mut v = Vault::init(src.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![src.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src_obj = SourceObject {
        id: "src_open_tool".into(),
        installation_id: inst.id.clone(),
        provider: "claude-code".into(),
        kind: SourceKind::JsonlFile,
        path: src.path().join("sess.jsonl"),
        portable_path: "sess.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: Some(10),
        mtime_ms: None,
    };
    v.upsert_source(&src_obj).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"type":"tool_use","id":"t1"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "tool_use".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src_obj.id.clone(),
            coordinate: "byte:0-30".into(),
            snapshot_id: None,
            native_id: Some("t1".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(serde_json::from_slice(bytes).unwrap()),
    };
    let after = SourceCursor {
        position: "30".into(),
        generation: 1,
        content_fingerprint: Some(hash.hex.clone()),
    };
    v.commit_batch_with_opts(
        &run,
        &src_obj.id,
        0,
        &SourceCursor::start(),
        &after,
        std::slice::from_ref(&rec),
        &[],
        1024,
        false,
    )
    .unwrap();
    // Production pipeline always writes an observation manifest; unit tests must too
    // (a missing manifest is a hard fail once the cursor has advanced).
    // raw_count omitted so gen-scoped count floor is not applied (test coords lack :gN).
    v.record_source_observation_manifest(
        &src_obj.id,
        1,
        "jsonl",
        &serde_json::json!({
            "kind": "jsonl",
            "generation": 1,
            "coordinates_truncated": true
        }),
    )
    .unwrap();

    let raw_id: String = v
        .conn()
        .query_row("SELECT id FROM raw_records LIMIT 1", [], |r| r.get(0))
        .unwrap();
    // Real session + call event so incompleteness is only the missing result.
    v.conn()
        .execute(
            "INSERT INTO sessions(id, provider, native_session_id, parent_session_id,
             started_at, ended_at, metadata_json, raw_record_id)
             VALUES ('sess_x', 'claude-code', 'native-x', NULL, NULL, NULL, '{}', ?1)",
            [&raw_id],
        )
        .unwrap();
    // Event content_hash + payload must match raw; only the tool half is open.
    let payload = std::str::from_utf8(bytes).unwrap();
    v.conn()
        .execute(
            "INSERT INTO events(id, session_id, sequence, event_type, native_type, occurred_at,
             content_hash_algo, content_hash_hex, payload_json, parent_event_id, raw_record_id)
             VALUES ('evt_call1', 'sess_x', 0, 'tool_call', 'tool_use', NULL,
             'sha256', ?2, ?3, NULL, ?1)",
            rusqlite::params![&raw_id, &hash.hex, payload],
        )
        .unwrap();
    // Half-open tool: call present, result NULL (matches live Claude Agent rows).
    v.conn()
        .execute(
            "INSERT INTO tool_executions(id, session_id, call_event_id, result_event_id,
             tool_name, status, metadata_json, raw_record_id)
             VALUES ('tool_open1', 'sess_x', 'evt_call1', NULL, 'Agent', 'called', '{}', ?1)",
            [&raw_id],
        )
        .unwrap();

    let rep = v.verify().unwrap();
    assert!(rep.ok, "open tool must not fail hard integrity: {:?}", rep);
    assert_eq!(rep.tool_ref_orphans, 0);
    assert_eq!(rep.tool_half_orphans, 1);
    assert!(
        rep.notes.iter().any(|n| n.starts_with("incompleteness:")),
        "expected incompleteness note: {:?}",
        rep.notes
    );

    let bak_rep = v.backup_to(bak.path(), Default::default()).unwrap();
    let path = v
        .restore_from_with_reproject(&bak_rep.path, &dest_path, |_| Ok(()))
        .unwrap()
        .restored_to;
    assert_eq!(path, dest_path);
    assert!(dest_path.join("vault.sqlite3").exists());
    let v2 = Vault::open(&dest_path).unwrap();
    let rep2 = v2.verify().unwrap();
    assert!(rep2.ok);
    assert_eq!(rep2.tool_half_orphans, 1);
}

#[test]
fn dangling_tool_refs_fail_verify_and_block_restore() {
    let src = tempdir().unwrap();
    let bak = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let dest_path = dest.path().join("should-not-adopt");

    let mut v = Vault::init(src.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![src.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src_obj = SourceObject {
        id: "src_dangle".into(),
        installation_id: inst.id.clone(),
        provider: "claude-code".into(),
        kind: SourceKind::JsonlFile,
        path: src.path().join("s.jsonl"),
        portable_path: "s.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: Some(1),
        mtime_ms: None,
    };
    v.upsert_source(&src_obj).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"x":1}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "x".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src_obj.id.clone(),
            coordinate: "byte:0-7".into(),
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
    v.commit_batch_with_opts(
        &run,
        &src_obj.id,
        0,
        &SourceCursor::start(),
        &SourceCursor {
            position: "7".into(),
            generation: 1,
            content_fingerprint: None,
        },
        std::slice::from_ref(&rec),
        &[],
        1024,
        false,
    )
    .unwrap();
    let raw_id: String = v
        .conn()
        .query_row("SELECT id FROM raw_records LIMIT 1", [], |r| r.get(0))
        .unwrap();
    // Dangling session + call event — must hard-fail, not incompleteness.
    v.conn()
        .execute(
            "INSERT INTO tool_executions(id, session_id, call_event_id, result_event_id,
             tool_name, status, metadata_json, raw_record_id)
             VALUES ('tool_bad', 'sess_missing', 'evt_missing', NULL, 'Agent', 'called', '{}', ?1)",
            [&raw_id],
        )
        .unwrap();
    let rep = v.verify().unwrap();
    assert!(!rep.ok, "dangling tool refs must hard-fail: {:?}", rep);
    assert!(rep.tool_ref_orphans >= 1);
    let bak_rep = v.backup_to(bak.path(), Default::default()).unwrap();
    let err = v.restore_from_with_reproject(&bak_rep.path, &dest_path, |_| Ok(()));
    assert!(err.is_err(), "restore must reject dangling tool refs");
    assert!(
        !dest_path.join("vault.sqlite3").exists() || Vault::open(&dest_path).is_err(),
        "failed restore must not adopt"
    );
}

/// Commit one record above the inline threshold with a session and a message
/// event, plus the observation manifest the pipeline would write.
fn commit_oversized(v: &mut Vault, root: &std::path::Path, marker: &str) -> String {
    use tv_domain::canonical::{CanonicalEmission, CanonicalEntity, EventEntity, SessionEntity};
    let inst = tv_domain::source::make_installation(vec![root.to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_restore".into(),
        installation_id: inst.id.clone(),
        provider: "claude-code".into(),
        kind: SourceKind::JsonlFile,
        path: root.join("s.jsonl"),
        portable_path: "s.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let line =
        serde_json::json!({"type": "user", "content": format!("{marker} {}", "q".repeat(400))});
    let bytes = serde_json::to_vec(&line).unwrap();
    let hash = ContentHash::sha256_bytes(&bytes);
    let coord = format!("byte:0-{}:g1", bytes.len());
    let raw_id = tv_domain::ids::raw_record_id(&inst.id, &src.id, &coord, &hash).into_string();
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(&bytes),
        native_type: "user".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: coord,
            snapshot_id: None,
            native_id: None,
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(line.clone()),
    };
    let ems = vec![
        CanonicalEmission {
            raw_record_id: raw_id.clone(),
            confidence: 1.0,
            entity: CanonicalEntity::Session(SessionEntity {
                id: "sess_restore".into(),
                provider: "claude-code".into(),
                native_session_id: None,
                parent_session_id: None,
                started_at: None,
                ended_at: None,
                metadata: serde_json::json!({}),
            }),
        },
        CanonicalEmission {
            raw_record_id: raw_id.clone(),
            confidence: 1.0,
            entity: CanonicalEntity::Event(EventEntity {
                id: "evt_restore".into(),
                session_id: "sess_restore".into(),
                sequence: Some(0),
                event_type: "message".into(),
                native_type: "user".into(),
                occurred_at: None,
                content_hash: hash.clone(),
                payload: line,
                parent_event_id: None,
            }),
        },
    ];
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &SourceCursor {
            position: bytes.len().to_string(),
            generation: 1,
            content_fingerprint: None,
        },
        &[rec],
        &ems,
        64,
        false,
    )
    .unwrap();
    v.record_source_observation_manifest(
        &src.id,
        1,
        "jsonl",
        &serde_json::json!({"kind": "jsonl", "generation": 1, "coordinates_truncated": true}),
    )
    .unwrap();
    hash.hex
}

/// Restoring over an existing vault root keeps the old tree, including
/// keys/master.key; deleting it would leave the restored vault unreadable.
#[test]
fn restore_onto_existing_root_keeps_the_key_and_the_replaced_tree() {
    let base = tempdir().unwrap();
    let live = base.path().join("vault");
    let helper_root = base.path().join("helper");
    let bak = base.path().join("backups");

    let hash = {
        let mut v = Vault::init(&live).unwrap();
        v.enable_encryption(tv_store::keys::KeySource::Vault)
            .unwrap();
        let hash = commit_oversized(&mut v, base.path(), "RESTORE-MARKER");
        assert!(v.verify().unwrap().ok);
        let rep = v.backup_to(&bak, Default::default()).unwrap();
        assert!(!rep.key_included);
        assert!(
            rep.warnings
                .iter()
                .any(|w| w.contains("does not contain the encryption key")),
            "{:?}",
            rep.warnings
        );
        hash
    };
    let backup = std::fs::read_dir(&bak)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "sqlite3"))
        .unwrap();
    let key_before = std::fs::read(live.join("keys/master.key")).unwrap();

    let helper = Vault::init(&helper_root).unwrap();
    let rep = helper
        .restore_from_with_reproject(&backup, &live, |_| Ok(()))
        .unwrap();
    assert!(
        rep.key_copied_from
            .as_deref()
            .is_some_and(|s| s.starts_with("replaced vault")),
        "{rep:?}"
    );
    let aside = rep.replaced_tree.clone().expect("existing root is kept");
    assert_eq!(
        std::fs::read(aside.join("keys/master.key")).unwrap(),
        key_before,
        "the replaced tree keeps its key"
    );
    assert_eq!(
        std::fs::read(live.join("keys/master.key")).unwrap(),
        key_before
    );
    let restored = Vault::open(&live).unwrap();
    assert!(restored.verify().unwrap().ok);
    let opened = restored
        .open_sealed(r#"{"tv_sealed":{"v":1,"from":"raw"}}"#, &hash)
        .unwrap();
    assert!(opened.contains("RESTORE-MARKER"));
}

#[test]
fn restore_refuses_the_vault_running_it() {
    let base = tempdir().unwrap();
    let root = base.path().join("vault");
    let v = Vault::init(&root).unwrap();
    let rep = v
        .backup_to(&base.path().join("bak"), Default::default())
        .unwrap();
    for target in [root.clone(), base.path().to_path_buf(), root.join("inner")] {
        let err = v
            .restore_from_with_reproject(&rep.path, &target, |_| Ok(()))
            .unwrap_err();
        assert!(err.to_string().contains("overlaps the vault"), "{err}");
    }
    assert!(
        matches!(
            Vault::open_with_lock_timeout(&root, std::time::Duration::ZERO),
            Err(tv_store::vault::StoreError::Busy { .. })
        ),
        "still locked by v: nothing moved"
    );
    drop(v);
    assert!(Vault::open(&root).unwrap().verify().unwrap().ok);
}

/// The reproject gate runs on the production path and a failure leaves an
/// existing destination exactly as it was.
#[test]
fn reproject_failure_leaves_existing_destination_untouched() {
    let base = tempdir().unwrap();
    let src = Vault::init(base.path().join("src")).unwrap();
    src.set_config("from", "backup").unwrap();
    let rep = src
        .backup_to(&base.path().join("bak"), Default::default())
        .unwrap();
    let dest = base.path().join("dest");
    {
        let d = Vault::init(&dest).unwrap();
        d.set_config("from", "original").unwrap();
    }
    let err = src
        .restore_from_with_reproject(&rep.path, &dest, |_| {
            Err(tv_store::vault::StoreError::Invalid(
                "reproject mismatch".into(),
            ))
        })
        .unwrap_err();
    assert!(err.to_string().contains("reproject mismatch"));
    let d = Vault::open(&dest).unwrap();
    assert_eq!(d.get_config("from").unwrap().as_deref(), Some("original"));
    let leftovers: Vec<_> = std::fs::read_dir(base.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".tv-restore") || n.contains("pre-restore"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// A destination whose writer holds `vault.lock` is busy (exit 75 in the
/// CLI): nothing is moved, and the staged copy is removed.
#[test]
fn restore_onto_a_destination_in_use_is_busy_and_moves_nothing() {
    let base = tempdir().unwrap();
    let src = Vault::init(base.path().join("src")).unwrap();
    src.set_config("from", "backup").unwrap();
    let rep = src
        .backup_to(&base.path().join("bak"), Default::default())
        .unwrap();
    let dest = base.path().join("dest");
    let writer = Vault::init(&dest).unwrap();
    writer.set_config("from", "original").unwrap();

    let err = src
        .restore_from_with_reproject(&rep.path, &dest, |_| Ok(()))
        .unwrap_err();
    assert!(
        matches!(err, tv_store::vault::StoreError::Busy { .. }),
        "{err}"
    );
    drop(writer);
    let d = Vault::open(&dest).unwrap();
    assert_eq!(d.get_config("from").unwrap().as_deref(), Some("original"));
    let leftovers: Vec<_> = std::fs::read_dir(base.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".tv-restore") || n.contains("pre-restore"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn backup_includes_the_key_only_when_asked_and_restore_uses_it() {
    let base = tempdir().unwrap();
    let live = base.path().join("vault");
    let mut v = Vault::init(&live).unwrap();
    v.enable_encryption(tv_store::keys::KeySource::Vault)
        .unwrap();
    let hash = commit_oversized(&mut v, base.path(), "INCLUDED-KEY");
    let with_key = v
        .backup_to(
            &base.path().join("bak-key"),
            tv_store::ops::BackupOptions { include_key: true },
        )
        .unwrap();
    assert!(with_key.key_included);
    let key_file = base
        .path()
        .join("bak-key")
        .join(format!("keys-{}", with_key.backup_id))
        .join("master.key");
    assert!(key_file.is_file(), "{}", key_file.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let without = v
        .backup_to(&base.path().join("bak-nokey"), Default::default())
        .unwrap();
    drop(v);
    // The live vault, and with it the only other copy of the key, is gone.
    std::fs::remove_dir_all(&live).unwrap();

    let helper = Vault::init(base.path().join("helper")).unwrap();
    let err = helper
        .restore_from_with_reproject(&without.path, &base.path().join("r1"), |_| Ok(()))
        .unwrap_err();
    assert!(
        err.to_string().contains("no matching key was found"),
        "{err}"
    );
    assert!(!base.path().join("r1").exists());

    let rep = helper
        .restore_from_with_reproject(&with_key.path, &base.path().join("r2"), |_| Ok(()))
        .unwrap();
    assert!(rep
        .key_copied_from
        .as_deref()
        .is_some_and(|s| s.starts_with("backup")));
    let restored = Vault::open(base.path().join("r2")).unwrap();
    assert!(restored.verify().unwrap().ok);
    assert!(restored
        .open_sealed(r#"{"tv_sealed":{"v":1,"from":"raw"}}"#, &hash)
        .unwrap()
        .contains("INCLUDED-KEY"));
}
