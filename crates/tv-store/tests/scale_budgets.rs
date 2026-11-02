//! Declared scale budgets. These assert wall-clock time, so they are left
//! out of the default suite, where a loaded machine makes them flaky. Run them
//! on purpose, ideally in release mode:
//!
//! ```sh
//! cargo test --release -p tv-store --test scale_budgets -- --ignored
//! ```

use std::time::Instant;
use tempfile::tempdir;
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::Vault;

/// Budget: ingest 2000 small records under 30s debug; peak logical count exact.
#[test]
#[ignore = "wall-clock budget; run with --ignored (see the module docs)"]
fn ingest_2k_records_within_budget() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: "src_scale".into(),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: dir.path().join("big.jsonl"),
        portable_path: "big.jsonl".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let start = Instant::now();
    let mut cursor = SourceCursor::start();
    let mut records = Vec::new();
    for i in 0..2000 {
        let line = format!(r#"{{"type":"message","id":"{i}","seq":{i}}}"#);
        let bytes = line.into_bytes();
        let hash = ContentHash::sha256_bytes(&bytes);
        let coord = format!("byte:{}", i);
        records.push(RawRecordEnvelope {
            content_hash: hash,
            payload: RawPayload::inline_utf8(&bytes),
            native_type: "message".into(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: inst.id.clone(),
                source_id: src.id.clone(),
                coordinate: coord,
                snapshot_id: None,
                native_id: Some(i.to_string()),
                schema_fingerprint: None,
                parser_version: "0.1.0".into(),
                ingest_run_id: run.clone(),
            },
            parse_state: ParseState::Complete,
            parse_reason: None,
            native_json: None,
        });
        if records.len() == 100 {
            let after = SourceCursor {
                position: i.to_string(),
                generation: 1,
                content_fingerprint: None,
            };
            v.commit_batch_with_opts(
                &run,
                &src.id,
                (i / 100) as u32,
                &cursor,
                &after,
                &records,
                &[],
                64 * 1024,
                false,
            )
            .unwrap();
            cursor = after;
            records.clear();
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(v.status().unwrap().raw_records, 2000);
    // generous for debug CI
    assert!(
        elapsed.as_secs() < 30,
        "ingest 2k took too long: {elapsed:?}"
    );
    let t0 = Instant::now();
    let _ = v.rebuild_derived().unwrap();
    assert!(t0.elapsed().as_secs() < 30, "rebuild too slow");
}
