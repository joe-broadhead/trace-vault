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
    v.commit_batch(
        &run,
        &src_obj.id,
        0,
        &SourceCursor::start(),
        &after,
        std::slice::from_ref(&rec),
        &[],
        1024,
    )
    .unwrap();
    // Production pipeline always writes an observation manifest; unit tests must too
    // (audit re-P0-10: missing manifest is a hard fail when cursor advanced).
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
    // Event content_hash + payload must match raw (audit re-P0-2/4); only tool half is open.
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

    let bak_rep = v.backup_to(bak.path()).unwrap();
    let path = v.restore_from(&bak_rep.path, &dest_path).unwrap();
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
    v.commit_batch(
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
    let bak_rep = v.backup_to(bak.path()).unwrap();
    let err = v.restore_from(&bak_rep.path, &dest_path);
    assert!(err.is_err(), "restore must reject dangling tool refs");
    assert!(
        !dest_path.join("vault.sqlite3").exists() || Vault::open(&dest_path).is_err(),
        "failed restore must not adopt"
    );
}
