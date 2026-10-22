//! Synthetic fixtures for the harness-relay stores that are not the original seven.

use std::path::PathBuf;
use tv_adapters::providers::common::session_id;
use tv_adapters::providers::{DshAdapter, GooseAdapter, PiDurableAdapter, PrimeAdapter};
use tv_adapters::sdk::{Adapter, AdapterContext, JsonlLine};
use tv_domain::canonical::CanonicalEntity;
use tv_domain::hash::ContentHash;
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};

fn ctx(provider: &str, path: PathBuf, kind: SourceKind) -> AdapterContext {
    let portable = path.display().to_string();
    AdapterContext {
        installation_id: "inst".into(),
        source: SourceObject {
            id: format!("src_{provider}"),
            installation_id: "inst".into(),
            provider: provider.into(),
            kind,
            path: path.clone(),
            portable_path: portable,
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        },
        ingest_run_id: "run".into(),
        parser_version: "0.2.0".into(),
        read_path: path,
    }
}

fn tools(ems: &[tv_domain::canonical::CanonicalEmission]) -> Vec<(String, Option<String>)> {
    ems.iter()
        .filter_map(|e| match &e.entity {
            CanonicalEntity::ToolExecution(t) => Some((t.status.clone(), t.tool_name.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn goose_pairs_tool_request_and_response() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers/goose/sessions.db");
    let adapter = GooseAdapter;
    let ctx = ctx("goose", path, SourceKind::SqliteDb);
    let (_raws, ems, _) = adapter
        .read_sqlite_batch(&ctx, &SourceCursor::start(), 20)
        .unwrap();
    let got = tools(&ems);
    assert!(
        got.iter()
            .any(|(s, n)| s == "called" && n.as_deref() == Some("read")),
        "{got:?}"
    );
    assert!(got.iter().any(|(s, _)| s == "success"), "{got:?}");
    let natives: Vec<_> = ems
        .iter()
        .filter_map(|emission| match &emission.entity {
            CanonicalEntity::Session(session) => Some(session.native_session_id.clone()),
            _ => None,
        })
        .collect();
    assert!(
        natives
            .iter()
            .any(|native| native.as_deref() == Some("fixture")),
        "{natives:?}"
    );
    assert!(
        natives
            .iter()
            .all(|native| native.as_deref() != Some("goose-sess-1")),
        "{natives:?}"
    );
}

#[test]
fn prime_pairs_tool_call_and_result() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers/prime/sess-prime-1.jsonl");
    let adapter = PrimeAdapter;
    let ctx = ctx("prime", path.clone(), SourceKind::JsonlFile);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut all = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let bytes = line.as_bytes().to_vec();
        let line = JsonlLine {
            byte_start: i as u64,
            byte_end: (i + line.len()) as u64,
            content_hash: ContentHash::sha256_bytes(&bytes),
            line_bytes: bytes,
        };
        let (_raw, ems) = adapter.normalize_jsonl(&ctx, &line).unwrap();
        all.extend(ems);
    }
    let got = tools(&all);
    assert!(
        got.iter()
            .any(|(s, n)| s == "called" && n.as_deref() == Some("read")),
        "{got:?}"
    );
    assert!(
        got.iter()
            .any(|(s, n)| s == "ok" && n.as_deref() == Some("read")),
        "{got:?}"
    );
}

#[test]
fn dsh_session_id_is_the_directory_and_tools_pair() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers/dsh/sess-dsh-1/session.v3.jsonl");
    let adapter = DshAdapter;
    let ctx = ctx("dsh", path.clone(), SourceKind::JsonlFile);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut natives = Vec::new();
    let mut all = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let bytes = line.as_bytes().to_vec();
        let parsed = JsonlLine {
            byte_start: i as u64,
            byte_end: bytes.len() as u64,
            content_hash: ContentHash::sha256_bytes(&bytes),
            line_bytes: bytes,
        };
        let (_raw, ems) = adapter.normalize_jsonl(&ctx, &parsed).unwrap();
        for e in &ems {
            if let CanonicalEntity::Session(s) = &e.entity {
                natives.push(s.native_session_id.clone());
            }
        }
        all.extend(ems);
    }
    assert!(
        natives.iter().all(|n| n.as_deref() == Some("sess-dsh-1")),
        "{natives:?}"
    );
    let got = tools(&all);
    assert!(
        got.iter()
            .any(|(s, n)| s == "called" && n.as_deref() == Some("read")),
        "{got:?}"
    );
    assert!(got.iter().any(|(s, _)| s == "result"), "{got:?}");
}

#[test]
fn pi_durable_root_uses_the_file_stem_and_child_points_at_it() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers/pi-durable/hr-fixture.sqlite");
    let adapter = PiDurableAdapter;
    let ctx = ctx("pi-durable", path, SourceKind::SqliteDb);
    let (_raws, ems, _) = adapter
        .read_sqlite_batch(&ctx, &SourceCursor::start(), 20)
        .unwrap();
    let root = session_id("inst", "pi-durable", "hr-fixture");
    let child = session_id("inst", "pi-durable", "2");
    let mut saw_root = false;
    let mut saw_child = false;
    for e in &ems {
        if let CanonicalEntity::Session(s) = &e.entity {
            if s.id == root {
                saw_root = true;
                assert_eq!(s.native_session_id.as_deref(), Some("hr-fixture"));
                assert!(s.parent_session_id.is_none());
            }
            if s.id == child {
                saw_child = true;
                assert_eq!(s.parent_session_id.as_deref(), Some(root.as_str()));
            }
        }
    }
    assert!(saw_root && saw_child, "root={saw_root} child={saw_child}");
    let got = tools(&ems);
    assert!(
        got.iter()
            .any(|(s, n)| s == "called" && n.as_deref() == Some("read")),
        "{got:?}"
    );
    assert!(got.iter().any(|(s, _)| s == "result"), "{got:?}");
}
