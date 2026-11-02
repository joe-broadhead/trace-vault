//! Product durability / fault-boundary tests (M4).
//! Named boundaries: batch atomicity, backup/restore, encryption write path,
//! hostile inputs, lock contention simulation, mid-sequence interrupt
//! (second process cannot take lock). Migrate fail-closed lives in
//! `migrate.rs`.

use std::fs;
use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::security::is_hostile_path;
use tv_store::Vault;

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
        .commit_batch_with_opts(
            &run,
            &src.id,
            0,
            &before,
            &after,
            std::slice::from_ref(&rec),
            &[],
            1024,
            false,
        )
        .unwrap();
    assert_eq!(s1.inserted, 1);
    let s2 = v
        .commit_batch_with_opts(
            &run,
            &src.id,
            1,
            &after,
            &after,
            std::slice::from_ref(&rec),
            &[],
            1024,
            false,
        )
        .unwrap();
    assert_eq!(s2.previously_seen, 1);
    assert_eq!(v.status().unwrap().raw_records, 1);
}

#[test]
fn delete_by_provenance_redacts_and_blocks_search_resurrection() {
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
    let secret = br#"{"type":"x","api_key":"SUPERSECRET_DELETE_ME"}"#;
    let hash = ContentHash::sha256_bytes(secret);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(secret),
        native_type: "x".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-40".into(),
            snapshot_id: None,
            native_id: None,
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(serde_json::json!({"api_key":"SUPERSECRET_DELETE_ME"})),
    };
    let after = SourceCursor {
        position: "40".into(),
        generation: 1,
        content_fingerprint: None,
    };
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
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
    v.conn()
        .execute(
            "INSERT INTO sessions(id, provider, native_session_id, parent_session_id, started_at, ended_at, metadata_json, raw_record_id)
             VALUES ('s_del','ref',NULL,NULL,NULL,NULL,'{}',?1)",
            [&raw_id],
        )
        .unwrap();
    v.conn()
        .execute(
            "INSERT INTO events(id, session_id, sequence, event_type, native_type, occurred_at,
             content_hash_algo, content_hash_hex, payload_json, parent_event_id, raw_record_id)
             VALUES ('e_del','s_del',0,'message','x',NULL,'sha256',?1,?2,NULL,?3)",
            rusqlite::params![hash.hex, String::from_utf8_lossy(secret), raw_id],
        )
        .unwrap();
    v.rebuild_derived().unwrap();
    v.delete_by_provenance(&raw_id, false).unwrap();
    let payload: String = v
        .conn()
        .query_row(
            "SELECT payload_json FROM raw_records WHERE id=?1",
            [&raw_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        payload.contains("redacted") || payload.contains("tombstoned"),
        "payload should be redacted: {payload}"
    );
    assert!(!payload.contains("SUPERSECRET_DELETE_ME"));
    v.rebuild_derived().unwrap();
    let leaks: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM search_docs WHERE body_redacted LIKE '%SUPERSECRET%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaks, 0, "rebuild must not resurrect deleted secrets");
    assert!(!v.list_tombstones().unwrap().is_empty());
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
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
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
    let plan = v.delete_by_provenance(&raw_id, true).unwrap();
    assert_eq!(plan["dry_run"], true);
    assert!(plan.get("search_docs_affected").is_some());
    assert!(plan.get("out_of_scope").is_some());
    assert!(plan.get("orphan_blobs").is_some());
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

/// Tombstoned raw must not resurrect tools/edges on re-commit of same emissions.
#[test]
fn tombstone_blocks_tool_resurrection_on_reingest() {
    use tv_domain::canonical::{CanonicalEmission, CanonicalEntity, ToolExecutionEntity};
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_tomb".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("t.jsonl"),
        portable_path: "t.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: Some(10),
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let bytes = br#"{"type":"tool","id":"c1"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash.clone(),
        payload: RawPayload::inline_utf8(bytes),
        native_type: "tool".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-20:g1".into(),
            snapshot_id: None,
            native_id: Some("c1".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: Some(serde_json::from_slice(bytes).unwrap()),
    };
    let raw_id =
        tv_domain::ids::raw_record_id(&inst.id, &src.id, "byte:0-20:g1", &hash).into_string();
    // Need session for tool FK soft checks on verify
    let sess_em = CanonicalEmission {
        raw_record_id: raw_id.clone(),
        confidence: 1.0,
        entity: CanonicalEntity::Session(tv_domain::canonical::SessionEntity {
            id: "sess_t".into(),
            provider: "reference".into(),
            native_session_id: Some("n1".into()),
            parent_session_id: None,
            started_at: None,
            ended_at: None,
            metadata: serde_json::json!({}),
        }),
    };
    let evt_em = CanonicalEmission {
        raw_record_id: raw_id.clone(),
        confidence: 1.0,
        entity: CanonicalEntity::Event(tv_domain::canonical::EventEntity {
            id: "evt_t".into(),
            session_id: "sess_t".into(),
            sequence: Some(0),
            event_type: "tool_call".into(),
            native_type: "tool".into(),
            occurred_at: None,
            content_hash: hash.clone(),
            payload: serde_json::json!({}),
            parent_event_id: None,
        }),
    };
    let tool_em = CanonicalEmission {
        raw_record_id: raw_id.clone(),
        confidence: 1.0,
        entity: CanonicalEntity::ToolExecution(ToolExecutionEntity {
            id: "tool_t".into(),
            session_id: "sess_t".into(),
            call_event_id: Some("evt_t".into()),
            result_event_id: None,
            tool_name: Some("Agent".into()),
            status: "called".into(),
            metadata: serde_json::json!({}),
        }),
    };
    let after = SourceCursor {
        position: "20".into(),
        generation: 1,
        content_fingerprint: None,
    };
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
        std::slice::from_ref(&rec),
        &[sess_em.clone(), evt_em.clone(), tool_em.clone()],
        1024,
        false,
    )
    .unwrap();
    let tools_before: i64 = v
        .conn()
        .query_row("SELECT COUNT(*) FROM tool_executions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tools_before, 1);
    v.delete_by_provenance(&raw_id, false).unwrap();
    let tools_after_del: i64 = v
        .conn()
        .query_row("SELECT COUNT(*) FROM tool_executions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tools_after_del, 0);
    // Re-commit same raw+emissions — must not resurrect tools.
    v.commit_batch_with_opts(
        &run,
        &src.id,
        1,
        &after,
        &after,
        std::slice::from_ref(&rec),
        &[sess_em, evt_em, tool_em],
        1024,
        false,
    )
    .unwrap();
    let tools_after_re: i64 = v
        .conn()
        .query_row("SELECT COUNT(*) FROM tool_executions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        tools_after_re, 0,
        "tombstoned raw must not resurrect tool_executions"
    );
    // Replace provisional batch stub with a complete observation (pipeline does this).
    v.record_source_observation_manifest(
        &src.id,
        1,
        "jsonl",
        &serde_json::json!({
            "kind": "jsonl",
            "generation": 1,
            "provisional": false,
            "coordinates_truncated": true
        }),
    )
    .unwrap();
    let rep = v.verify().unwrap();
    assert_eq!(rep.tombstoned_graph_leaks, 0);
    assert!(rep.ok, "verify after tombstone reingest: {:?}", rep.notes);
}

#[test]
fn backup_restore_roundtrip() {
    let dir = tempdir().unwrap();
    let bak_parent = tempdir().unwrap();
    // A fresh destination is created owner-only.
    let bak = bak_parent.path().join("backups");
    let restored = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    v.set_config("theme", "dark").unwrap();
    let blobs = dir.path().join("blobs").join("ab");
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join("abblobhash"), b"blob-bytes").unwrap();
    let rep = v.backup_to(&bak, Default::default()).unwrap();
    assert!(rep.path.exists());
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    let man = bak.join(format!("vault-backup-{}.manifest.json", rep.backup_id));
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&man).unwrap()).unwrap();
    assert_eq!(manifest["blob_file_count"], 1);
    assert_eq!(manifest["encryption_key_included"], false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&bak), 0o700);
        assert_eq!(mode(&rep.path), 0o600);
        assert_eq!(mode(&man), 0o600);
        let blob = bak
            .join(format!("blobs-{}", rep.backup_id))
            .join("ab")
            .join("abblobhash");
        assert_eq!(mode(&blob), 0o600);
    }
    assert!(
        bak.join(format!("blobs-{}", rep.backup_id)).exists(),
        "backup must copy blobs sibling"
    );
    // An existing empty directory is simply replaced.
    let restored_rep = v
        .restore_from_with_reproject(&rep.path, restored.path(), |_| Ok(()))
        .unwrap();
    assert_eq!(restored_rep.replaced_tree, None);
    let v2 = Vault::open(&restored_rep.restored_to).unwrap();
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

/// Owner-only modes for the vault, its database, and an in-vault key. The
/// no-plaintext guarantees for encrypted records live in `tv-store`'s
/// `crypto` tests and `tv-ingest/tests/encryption_at_rest.rs`.
#[test]
fn encryption_key_and_vault_permissions() {
    let dir = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    let rep = v
        .enable_encryption(tv_store::keys::KeySource::Vault)
        .unwrap();
    assert!(rep.key_created);
    assert!(
        rep.warnings.iter().any(|w| w.contains("inside the vault")),
        "an in-vault key is reported honestly: {:?}",
        rep.warnings
    );
    let key_path = tv_store::keys::vault_key_path(dir.path());
    assert!(key_path.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir.path()), 0o700);
        assert_eq!(mode(&dir.path().join("vault.sqlite3")), 0o600);
        assert_eq!(mode(key_path.parent().unwrap()), 0o700);
        assert_eq!(mode(&key_path), 0o600);
    }
    let err = v
        .enable_encryption(tv_store::keys::KeySource::Vault)
        .unwrap_err();
    assert!(err.to_string().contains("already enabled"), "{err}");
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
    v.set_config("api_token", "super-secret-token-value")
        .unwrap();
    v.set_config("theme", "dark").unwrap();
    let path = v.support_bundle(out.path()).unwrap();
    let body = fs::read_to_string(path).unwrap();
    assert!(body.contains("support") || body.contains("status"));
    assert!(!body.contains("\"payload_json\""));
    assert!(body.contains("no raw payloads"));
    assert!(
        !body.contains("super-secret-token-value"),
        "support bundle must redact config secrets: {body}"
    );
    assert!(body.contains("[REDACTED]") || body.contains("redacted"));
}

/// Second open while first holds lock must fail (multi-process boundary).
#[test]
fn exclusive_lock_rejects_second_open() {
    let dir = tempdir().unwrap();
    let _v1 = Vault::init(dir.path()).unwrap();
    let err = Vault::open(dir.path());
    assert!(err.is_err(), "second open should fail while lock held");
}

/// After N successful commits, vault remains consistent (crash-boundary durable output).
#[test]
fn post_commit_interrupt_leaves_consistent_counts() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_int".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("c.jsonl"),
        portable_path: "c.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    // Continuous batch chain: each cursor_before equals previous cursor_after
    // (audit re-P0-1: discontinuous chains must fail verify).
    let mut before = SourceCursor::start();
    for i in 0..5 {
        let bytes = format!(r#"{{"type":"m","id":"{i}"}}"#);
        let hash = ContentHash::sha256_bytes(bytes.as_bytes());
        // Contiguous production-style byte ranges ending at cursor.
        let start = i * 10;
        let end = (i + 1) * 10;
        let rec = RawRecordEnvelope {
            content_hash: hash.clone(),
            payload: RawPayload::inline_utf8(bytes.as_bytes()),
            native_type: "m".into(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: inst.id.clone(),
                source_id: src.id.clone(),
                coordinate: format!("byte:{start}-{end}:g1"),
                snapshot_id: None,
                native_id: Some(i.to_string()),
                schema_fingerprint: None,
                parser_version: "0.1.0".into(),
                ingest_run_id: run.clone(),
            },
            parse_state: ParseState::Complete,
            parse_reason: None,
            native_json: None,
        };
        let after = SourceCursor {
            position: end.to_string(),
            generation: 1,
            content_fingerprint: None,
        };
        v.commit_batch_with_opts(
            &run,
            &src.id,
            i as u32,
            &before,
            &after,
            std::slice::from_ref(&rec),
            &[],
            1024,
            false,
        )
        .unwrap();
        before = after;
        // Each commit is a durability boundary: count matches commits so far.
        assert_eq!(v.status().unwrap().raw_records, (i + 1) as i64);
    }
    v.record_source_observation_manifest(
        &src.id,
        1,
        "jsonl",
        &serde_json::json!({
            "kind": "jsonl",
            "generation": 1,
            "provisional": false,
            "coordinates_truncated": true
        }),
    )
    .unwrap();
    let rep = v.verify().unwrap();
    assert!(rep.ok, "verify after commits: {:?}", rep);
    assert_eq!(v.status().unwrap().raw_records, 5);
}

/// An event whose raw record and session are missing cannot be opened.
/// `migrate` runs `PRAGMA foreign_key_check` and fails closed before verify.
#[test]
fn open_fails_closed_when_an_event_points_at_a_missing_raw() {
    let dir = tempdir().unwrap();
    let v = Vault::init(dir.path()).unwrap();
    drop(v);
    let db = dir.path().join("vault.sqlite3");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
    conn.execute(
        "INSERT INTO events(id, session_id, sequence, event_type, native_type, occurred_at, content_hash_algo, content_hash_hex, payload_json, parent_event_id, raw_record_id) \
         VALUES ('e1','s-missing',0,'x','x',NULL,'sha256','deadbeef','{}',NULL,'missing')",
        [],
    )
    .unwrap();
    drop(conn);
    match Vault::open(dir.path()) {
        Err(tv_store::vault::StoreError::Migrate(
            tv_store::migrate::MigrateError::Interrupted(msg),
        )) => {
            assert!(msg.contains("foreign key"), "{msg}");
        }
        Err(err) => panic!("expected fail-closed open, got {err}"),
        Ok(_) => panic!("expected fail-closed open"),
    }
}
