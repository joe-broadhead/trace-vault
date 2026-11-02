//! Prove failed commits do not advance source cursors (silent-loss fix).

use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::Vault;

/// When commit_batch fails, the vault cursor must remain at the pre-batch position.
#[test]
fn failed_batch_does_not_persist_advanced_cursor() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_cursor".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("a.jsonl"),
        portable_path: "a.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let before = SourceCursor::start();
    let after = SourceCursor {
        position: "999".into(),
        generation: 1,
        content_fingerprint: Some("fp".into()),
    };
    // Force failure by using an invalid source_id FK
    let bytes = br#"{"type":"m"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash,
        payload: RawPayload::inline_utf8(bytes),
        native_type: "m".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: "missing_source".into(),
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
    let err = v.commit_batch_with_opts(
        &run,
        "missing_source",
        0,
        &before,
        &after,
        std::slice::from_ref(&rec),
        &[],
        1024,
        false,
    );
    assert!(err.is_err(), "expected commit to fail");
    // Cursor for the real source must still be at start (never wrote after).
    let cur = v.get_cursor(&src.id).unwrap();
    assert_eq!(cur.position, "0");
    // Even the missing source should not have a cursor after failed tx
    let cur2 = v.get_cursor("missing_source").unwrap();
    assert_eq!(cur2.position, "0");
}

/// Successful commit advances; subsequent failed commit leaves previous committed cursor.
#[test]
fn successful_then_failed_preserves_last_good_cursor() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_ok".into(),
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
    let bytes = br#"{"type":"m","id":"1"}"#;
    let hash = ContentHash::sha256_bytes(bytes);
    let rec = RawRecordEnvelope {
        content_hash: hash,
        payload: RawPayload::inline_utf8(bytes),
        native_type: "m".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: src.id.clone(),
            coordinate: "byte:0-20".into(),
            snapshot_id: None,
            native_id: Some("1".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: None,
    };
    let mid = SourceCursor {
        position: "20".into(),
        generation: 1,
        content_fingerprint: None,
    };
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &mid,
        std::slice::from_ref(&rec),
        &[],
        1024,
        false,
    )
    .unwrap();
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "20");

    // Second batch attempts advance to 999 but uses bad source FK
    let bytes2 = br#"{"type":"m","id":"2"}"#;
    let hash2 = ContentHash::sha256_bytes(bytes2);
    let rec2 = RawRecordEnvelope {
        content_hash: hash2,
        payload: RawPayload::inline_utf8(bytes2),
        native_type: "m".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.id.clone(),
            source_id: "nope".into(),
            coordinate: "byte:20-40".into(),
            snapshot_id: None,
            native_id: Some("2".into()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.clone(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: None,
    };
    let far = SourceCursor {
        position: "999".into(),
        generation: 1,
        content_fingerprint: None,
    };
    let _ = v.commit_batch_with_opts(
        &run,
        "nope",
        1,
        &mid,
        &far,
        std::slice::from_ref(&rec2),
        &[],
        1024,
        false,
    );
    // Good source cursor stays at last successful commit.
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "20");
}
