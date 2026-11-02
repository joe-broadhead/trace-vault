//! Property and differential tests (M4 JOE-1432).

use tempfile::tempdir;
use tv_domain::encoding::canonical_json_string;
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;
use tv_store::Vault;

fn insert_n(v: &mut Vault, n: usize, prefix: &str, batch_size: usize) {
    assert!(batch_size > 0, "batch_size must be positive");
    let inst = tv_domain::source::make_installation(vec![v.root.clone()]);
    v.upsert_installation(&inst).unwrap();
    let src = SourceObject {
        id: format!("src_{prefix}"),
        installation_id: inst.id.clone(),
        provider: "reference".into(),
        kind: SourceKind::JsonlFile,
        path: v.root.join(format!("{prefix}.jsonl")),
        portable_path: format!("{prefix}.jsonl"),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let mut before = SourceCursor::start();
    let mut batch_index: u32 = 0;
    let mut records: Vec<RawRecordEnvelope> = Vec::with_capacity(batch_size);
    let mut i = 0usize;
    while i < n {
        records.clear();
        let end = (i + batch_size).min(n);
        while i < end {
            let bytes = format!(r#"{{"type":"m","id":"{prefix}-{i}","body":"x{i}"}}"#);
            let hash = ContentHash::sha256_bytes(bytes.as_bytes());
            let rec = RawRecordEnvelope {
                content_hash: hash,
                payload: RawPayload::inline_utf8(bytes.as_bytes()),
                native_type: "m".into(),
                observed_at: now_utc().to_rfc3339(),
                coordinate: ProvenanceCoordinate {
                    installation_id: inst.id.clone(),
                    source_id: src.id.clone(),
                    coordinate: format!("byte:{}-{}:g1", i * 10, (i + 1) * 10),
                    snapshot_id: None,
                    native_id: Some(format!("{prefix}-{i}")),
                    schema_fingerprint: None,
                    parser_version: "0.1.0".into(),
                    ingest_run_id: run.clone(),
                },
                parse_state: ParseState::Complete,
                parse_reason: None,
                native_json: None,
            };
            records.push(rec);
            i += 1;
        }
        let after = SourceCursor {
            position: (i * 10).to_string(),
            generation: 1,
            content_fingerprint: None,
        };
        v.commit_batch(
            &run,
            &src.id,
            batch_index,
            &before,
            &after,
            &records,
            &[],
            1024,
        )
        .unwrap();
        before = after;
        batch_index += 1;
    }
    // Production pipeline writes an independent observation; unit path replaces provisional.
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
}

#[test]
fn property_hash_stable_across_key_order() {
    let a = serde_json::json!({"z":1,"a":{"y":2,"b":3}});
    let b = serde_json::json!({"a":{"b":3,"y":2},"z":1});
    let sa = canonical_json_string(&a).unwrap();
    let sb = canonical_json_string(&b).unwrap();
    assert_eq!(sa, sb);
    assert_eq!(
        ContentHash::sha256_bytes(sa.as_bytes()).hex,
        ContentHash::sha256_bytes(sb.as_bytes()).hex
    );
}

#[test]
fn property_ids_deterministic() {
    let id1 = DeterministicId::from_parts("evt", &["sess", "provider", "native-1"]);
    let id2 = DeterministicId::from_parts("evt", &["sess", "provider", "native-1"]);
    let id3 = DeterministicId::from_parts("evt", &["sess", "provider", "native-2"]);
    assert_eq!(id1, id2);
    assert_ne!(id1, id3);
}

#[test]
fn differential_batch_size_same_final_count() {
    let d1 = tempdir().unwrap();
    let d2 = tempdir().unwrap();
    let mut v1 = Vault::init(d1.path()).unwrap();
    let mut v2 = Vault::init(d2.path()).unwrap();
    insert_n(&mut v1, 20, "a", 1);
    insert_n(&mut v2, 20, "a", 20);
    assert_eq!(
        v1.status().unwrap().raw_records,
        v2.status().unwrap().raw_records
    );
    v1.rebuild_derived().unwrap();
    v2.rebuild_derived().unwrap();
    assert_eq!(v1.status().unwrap().raw_records, 20);
    assert_eq!(v2.status().unwrap().raw_records, 20);
}

#[test]
fn differential_rebuild_idempotent() {
    let d = tempdir().unwrap();
    let mut v = Vault::init(d.path()).unwrap();
    insert_n(&mut v, 15, "r", 5);
    v.rebuild_derived().unwrap();
    let s1 = v.status().unwrap().raw_records;
    v.rebuild_derived().unwrap();
    let s2 = v.status().unwrap().raw_records;
    assert_eq!(s1, s2);
    assert!(v.verify().unwrap().ok);
}

#[test]
fn redaction_non_leakage_examples() {
    // The seeded property test lives in `redaction_corpus.rs`; these are the
    // realistic shapes that used to slip through (Bearer after a generic
    // `key:` rule, JSON leaves skipped by the key walk).
    let samples = [
        ("Authorization: Bearer abc123def456ghi", "abc123def456ghi"),
        ("api_key=abcdef0123456789", "abcdef0123456789"),
        ("password: hunter2hunter2", "hunter2hunter2"),
        (
            r#"{"cmd":"curl -H 'Authorization: Bearer tok9z8y7x6w5v4u' x"}"#,
            "tok9z8y7x6w5v4u",
        ),
    ];
    for (s, secret) in samples {
        let out = tv_store::derive::redact_text(s);
        assert!(!out.contains(secret), "leaked in {out}");
    }
}
