//! Phase 1: `Vault::build_context_pack` over real fixture ingestion.

use std::path::PathBuf;
use tempfile::tempdir;
use tv_domain::context_pack::{
    ContextPackSpec, NativeSessionRef, PackRedaction, TurnRole, TurnTrust,
};
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn fixtures_root() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"))
        .expect("canonicalize fixtures root")
}

fn ingested_vault() -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let cfg = IngestConfig {
        roots: vec![fixtures_root()],
        ..Default::default()
    };
    ingest(&mut v, &cfg).expect("ingest fixtures");
    v.rebuild_derived().expect("rebuild derived");
    (dir, v)
}

fn pi_spec() -> ContextPackSpec {
    ContextPackSpec {
        native_sessions: vec![NativeSessionRef {
            provider: "pi".into(),
            native_session_id: "sess-pi-1".into(),
        }],
        logical_session_id: Some("ls_test".into()),
        ..Default::default()
    }
}

#[test]
fn builds_pack_with_origin_and_turns() {
    let (_dir, v) = ingested_vault();
    let pack = v.build_context_pack(&pi_spec()).unwrap();

    assert_eq!(pack.pack_version, "1");
    assert_eq!(pack.origin.segments.len(), 1);
    let seg = &pack.origin.segments[0];
    assert_eq!(seg.harness, "pi");
    assert_eq!(seg.native_session_id.as_deref(), Some("sess-pi-1"));
    assert!(!seg.genesis_raw_record_id.is_empty());

    assert!(
        pack.turns
            .iter()
            .any(|t| t.role == TurnRole::User && t.text.contains("hello fixture")),
        "expected the user turn; got {:?}",
        pack.turns
    );
    assert!(
        pack.turns
            .iter()
            .any(|t| t.role == TurnRole::Assistant && t.text == "hi"),
        "expected the assistant turn; got {:?}",
        pack.turns
    );
    // User turns are trusted as user-authored; assistant as model-authored.
    assert!(pack.turns.iter().any(|t| t.trust == TurnTrust::User));
    assert!(pack.turns.iter().any(|t| t.trust == TurnTrust::Model));

    assert!(pack.verify_integrity(), "pack must verify its own hashes");
    assert!(
        pack.pack_id.starts_with("cp_") && pack.pack_id.len() == 35,
        "unexpected pack id {}",
        pack.pack_id
    );
}

#[test]
fn pack_id_is_content_addressed_and_deterministic() {
    let (_dir, v) = ingested_vault();
    let a = v.build_context_pack(&pi_spec()).unwrap();
    let b = v.build_context_pack(&pi_spec()).unwrap();
    // Granular first, so a failure names the field that drifted.
    assert_eq!(a.origin, b.origin, "origin must be deterministic");
    assert_eq!(a.turns, b.turns, "turns must be deterministic");
    assert_eq!(
        a.working_state, b.working_state,
        "working_state must be deterministic"
    );
    assert_eq!(a.budget, b.budget, "budget must be deterministic");
    assert_eq!(
        a.pack_id, b.pack_id,
        "content-addressed id must ignore generated_at"
    );
}

#[test]
fn tool_output_is_excluded_by_default_and_recorded() {
    let (_dir, v) = ingested_vault();
    let pack = v.build_context_pack(&pi_spec()).unwrap();
    assert!(
        !pack.turns.iter().any(|t| t.role == TurnRole::Tool),
        "tool turns must be excluded by default"
    );
    assert!(
        pack.budget
            .elided
            .iter()
            .any(|e| matches!(e.kind, tv_domain::context_pack::ElisionKind::ToolOutput)),
        "policy exclusion must be recorded: {:?}",
        pack.budget.elided
    );

    let mut with_tools = pi_spec();
    with_tools.include_tool_output = true;
    let pack2 = v.build_context_pack(&with_tools).unwrap();
    assert!(
        pack2
            .turns
            .iter()
            .any(|t| t.role == TurnRole::Tool && t.trust == TurnTrust::UntrustedToolOutput),
        "include_tool_output must surface tool turns as untrusted: {:?}",
        pack2.turns
    );
}

#[test]
fn tiny_budget_records_elision_and_bounds_size() {
    let (_dir, v) = ingested_vault();
    let mut spec = pi_spec();
    spec.budget_tokens = 1;
    let pack = v.build_context_pack(&spec).unwrap();
    assert!(pack.verify_integrity());
    assert!(
        pack.budget
            .elided
            .iter()
            .any(|e| matches!(e.kind, tv_domain::context_pack::ElisionKind::Turns)),
        "tiny budget must record dropped turns: {:?}",
        pack.budget.elided
    );
    assert!(
        pack.turns.len() <= 2,
        "tiny budget should keep only the most recent turn(s): {}",
        pack.turns.len()
    );
}

#[test]
fn hard_cap_meets_the_bound_or_reaches_its_floor() {
    let (_dir, v) = ingested_vault();
    // A hard cap trims optional content (working_state, then turns) and records
    // it. Origin + metadata are mandatory, so a cap below that floor cannot be
    // met; the pack must then contain no optional content.
    for cap in [600usize, 800, 1000, 1500] {
        let mut spec = pi_spec();
        spec.budget_tokens = 1_000_000; // huge soft budget
        spec.max_pack_bytes = cap;
        let pack = v.build_context_pack(&spec).unwrap();
        let len = serde_json::to_vec(&pack).unwrap().len();
        assert!(pack.verify_integrity());
        assert!(
            len <= cap || (pack.turns.is_empty() && pack.working_state.is_none()),
            "cap={cap} len={len} turns={} working={}",
            pack.turns.len(),
            pack.working_state.is_some()
        );
    }

    // A cap that cannot be met without trimming must record why.
    let mut spec = pi_spec();
    spec.max_pack_bytes = 600;
    let pack = v.build_context_pack(&spec).unwrap();
    assert!(
        pack.budget
            .elided
            .iter()
            .any(|e| e.reason.contains("max_pack_bytes")),
        "expected a max_pack_bytes elision: {:?}",
        pack.budget.elided
    );
}

#[test]
fn redaction_policy_is_reflected() {
    let (_dir, v) = ingested_vault();
    let mut spec = pi_spec();
    spec.redaction = PackRedaction::None;
    let pack = v.build_context_pack(&spec).unwrap();
    assert!(!pack.redaction.applied);
    assert_eq!(pack.redaction.policy, "none");
}

#[test]
fn no_selector_yields_empty_origin() {
    let (_dir, v) = ingested_vault();
    let pack = v.build_context_pack(&ContextPackSpec::default()).unwrap();
    assert!(pack.origin.segments.is_empty());
    assert!(pack.turns.is_empty());
    assert!(pack.verify_integrity());
}

/// With explicit selectors, the first one is the primary origin (the marker
/// names `origin.segments[0]`), so the caller's order must be preserved rather
/// than re-sorted by a content-hash id tiebreak.
#[test]
fn explicit_origin_order_is_preserved() {
    let (_dir, v) = ingested_vault();
    let grok = NativeSessionRef {
        provider: "grok".into(),
        native_session_id: "grok-sess-1".into(),
    };
    let pi = NativeSessionRef {
        provider: "pi".into(),
        native_session_id: "sess-pi-1".into(),
    };

    let grok_first = v
        .build_context_pack(&ContextPackSpec {
            native_sessions: vec![grok.clone(), pi.clone()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(grok_first.origin.segments[0].harness, "grok");

    let pi_first = v
        .build_context_pack(&ContextPackSpec {
            native_sessions: vec![pi, grok],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(pi_first.origin.segments[0].harness, "pi");
}
