//! Fault-injection via TRACE_VAULT_INJECT_* env (deterministic, no process kill).

use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::Vault;

/// `TRACE_VAULT_INJECT_*` are process-global env vars, so the tests below that
/// set them must not run concurrently: without this lock one test's injected
/// failure leaks into another's commit and fails it spuriously.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_rec(inst: &str, src: &str, run: &str, n: u8) -> RawRecordEnvelope {
    let bytes = format!(r#"{{"type":"m","id":"{n}"}}"#);
    let hash = ContentHash::sha256_bytes(bytes.as_bytes());
    RawRecordEnvelope {
        content_hash: hash,
        payload: RawPayload::inline_utf8(bytes.as_bytes()),
        native_type: "m".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: inst.into(),
            source_id: src.into(),
            coordinate: format!("byte:{n}"),
            snapshot_id: None,
            native_id: Some(n.to_string()),
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: run.into(),
        },
        parse_state: ParseState::Complete,
        parse_reason: None,
        native_json: None,
    }
}

#[test]
fn inject_commit_fail_leaves_cursor_unmoved() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_inj".into(),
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
        position: "100".into(),
        generation: 1,
        content_fingerprint: None,
    };
    let rec = one_rec(&inst.id, &src.id, &run, 1);

    // First commit succeeds
    v.commit_batch(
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
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "100");

    // Inject fail on next batch
    std::env::set_var("TRACE_VAULT_INJECT_COMMIT_FAIL", "1");
    let after2 = SourceCursor {
        position: "200".into(),
        generation: 1,
        content_fingerprint: None,
    };
    let rec2 = one_rec(&inst.id, &src.id, &run, 2);
    let err = v.commit_batch(
        &run,
        &src.id,
        1,
        &after,
        &after2,
        std::slice::from_ref(&rec2),
        &[],
        1024,
    );
    std::env::remove_var("TRACE_VAULT_INJECT_COMMIT_FAIL");
    assert!(err.is_err());
    // Cursor must remain at last successful commit
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "100");
    assert_eq!(v.status().unwrap().raw_records, 1);
}

#[test]
fn inject_fail_after_batch_index() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_aft".into(),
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
    std::env::set_var("TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER", "1");
    let rec = one_rec(&inst.id, &src.id, &run, 1);
    let r0 = v.commit_batch(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &SourceCursor {
            position: "10".into(),
            generation: 1,
            content_fingerprint: None,
        },
        std::slice::from_ref(&rec),
        &[],
        1024,
    );
    assert!(r0.is_ok());
    let rec2 = one_rec(&inst.id, &src.id, &run, 2);
    let r1 = v.commit_batch(
        &run,
        &src.id,
        1,
        &SourceCursor {
            position: "10".into(),
            generation: 1,
            content_fingerprint: None,
        },
        &SourceCursor {
            position: "20".into(),
            generation: 1,
            content_fingerprint: None,
        },
        std::slice::from_ref(&rec2),
        &[],
        1024,
    );
    std::env::remove_var("TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER");
    assert!(r1.is_err());
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "10");
}
