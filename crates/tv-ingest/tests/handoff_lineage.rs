//! Phase 4: the in-band handoff marker becomes canonical lineage.
//!
//! A seeded seed prompt (produced by harness-relay's `render_seed_prompt`) starts
//! with `[trace-vault:handoff v1 pack=… origin=… logical=…]`. Ingesting the
//! harness's native store must turn that into a canonical `handoff` edge and tag
//! the session with its logical id — from sealed evidence, not a side claim.

use tempfile::tempdir;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

const PACK: &str = "cp_0123456789abcdef0123456789abcdef";

fn write_pi_session(root: &std::path::Path, origin: &str) {
    let dir = root.join("pi");
    std::fs::create_dir_all(&dir).unwrap();
    let body = format!(
        r#"{{"type":"session","version":3,"id":"pi-handoff-1","timestamp":"2026-07-01T12:00:00.000Z","cwd":"/tmp/demo"}}
{{"type":"message","id":"m1","parentId":null,"timestamp":"2026-07-01T12:00:01.000Z","role":"user","sessionId":"pi-handoff-1","content":"[trace-vault:handoff v1 pack={PACK} origin={origin} logical=ls_abc]\n\nPrior context carried over: we chose SQLite."}}
{{"type":"message","id":"m2","parentId":"m1","timestamp":"2026-07-01T12:00:02.000Z","role":"assistant","sessionId":"pi-handoff-1","content":"ok"}}
"#
    );
    std::fs::write(dir.join("session.jsonl"), body).unwrap();
}

fn ingest_root(root: &std::path::Path) -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let cfg = IngestConfig {
        roots: vec![std::fs::canonicalize(root).unwrap()],
        ..Default::default()
    };
    ingest(&mut v, &cfg).expect("ingest");
    let _ = v.rebuild_derived();
    (dir, v)
}

#[test]
fn marker_ingests_as_a_handoff_edge() {
    let src = tempdir().unwrap();
    write_pi_session(src.path(), "sess_origin");
    let (_vault_dir, v) = ingest_root(src.path());

    // One handoff edge, origin -> target session.
    let (etype, from, to): (String, String, String) = v
        .conn()
        .query_row(
            "SELECT edge_type, from_id, to_id FROM edges WHERE edge_type='handoff'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("a handoff edge must exist");
    assert_eq!(etype, "handoff");
    assert_eq!(from, "sess_origin");

    // The edge's target is the ingested session, and its raw evidence is the seed.
    let target_session: String = v
        .conn()
        .query_row(
            "SELECT id FROM sessions WHERE native_session_id='pi-handoff-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(to, target_session);

    // The session is tagged with the logical id, and carries the pack in evidence.
    let meta: String = v
        .conn()
        .query_row(
            "SELECT metadata_json FROM sessions WHERE id=?1",
            [&target_session],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        meta.contains("logical_session_id") && meta.contains("ls_abc"),
        "session metadata must carry the logical id: {meta}"
    );
    let evidence: String = v
        .conn()
        .query_row(
            "SELECT evidence_json FROM edges WHERE edge_type='handoff'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        evidence.contains(PACK),
        "edge evidence must cite the pack: {evidence}"
    );
}

#[test]
fn an_un_ingested_origin_is_incompleteness_not_corruption() {
    let src = tempdir().unwrap();
    write_pi_session(src.path(), "sess_not_ingested");
    let (_vault_dir, v) = ingest_root(src.path());

    let report = v.verify().unwrap();
    assert!(
        report.ok,
        "a dangling handoff origin must not fail verify: {report:?}"
    );
    assert_eq!(
        report.handoff_origin_orphans, 1,
        "the missing origin must be counted: {report:?}"
    );
    assert!(
        report
            .notes
            .iter()
            .any(|n| n.starts_with("incompleteness:") && n.contains("handoff_origin_orphans")),
        "must be surfaced as incompleteness (exit 2): {:?}",
        report.notes
    );
}

#[test]
fn re_ingesting_the_marker_does_not_duplicate_the_edge() {
    let src = tempdir().unwrap();
    write_pi_session(src.path(), "sess_origin");
    let (_vault_dir, mut v) = ingest_root(src.path());

    // Second ingest of the same unchanged source.
    let cfg = IngestConfig {
        roots: vec![std::fs::canonicalize(src.path()).unwrap()],
        ..Default::default()
    };
    ingest(&mut v, &cfg).expect("re-ingest");

    let n: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM edges WHERE edge_type='handoff'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        n, 1,
        "the deterministic edge id must make re-ingest idempotent"
    );
}

#[test]
fn no_marker_no_edge() {
    let src = tempdir().unwrap();
    let dir = src.path().join("pi");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("session.jsonl"),
        "{\"type\":\"session\",\"version\":3,\"id\":\"p1\",\"timestamp\":\"2026-07-01T12:00:00.000Z\"}\n\
         {\"type\":\"message\",\"id\":\"m1\",\"role\":\"user\",\"sessionId\":\"p1\",\"content\":\"just a normal message\"}\n",
    )
    .unwrap();
    let (_vault_dir, v) = ingest_root(src.path());
    let n: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM edges WHERE edge_type='handoff'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

fn write_grok_session(root: &std::path::Path) {
    let dir = root.join("grok");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("events.jsonl"),
        "{\"ts\":\"2026-07-01T12:00:00.000Z\",\"type\":\"user_message\",\"session_id\":\"grok-sess-1\",\"text\":\"ORIGIN SECRET CONTENT\"}\n",
    )
    .unwrap();
}

fn write_pi_seed(root: &std::path::Path, origin_session: &str) {
    write_pi_session(root, origin_session);
}

/// Deleting origin evidence must also tombstone the handoff seed that embeds it.
#[test]
fn deleting_an_origin_cascades_to_the_handoff_seed() {
    let src = tempdir().unwrap();
    write_grok_session(src.path());
    let cfg = || IngestConfig {
        roots: vec![std::fs::canonicalize(src.path()).unwrap()],
        ..Default::default()
    };
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    ingest(&mut v, &cfg()).unwrap();

    let origin_session: String = v
        .conn()
        .query_row(
            "SELECT id FROM sessions WHERE native_session_id='grok-sess-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let origin_raw: String = v
        .conn()
        .query_row(
            "SELECT raw_record_id FROM events WHERE session_id=?1 LIMIT 1",
            [&origin_session],
            |r| r.get(0),
        )
        .unwrap();

    // Add the seeded segment, pointing at the real origin session id.
    write_pi_seed(src.path(), &origin_session);
    ingest(&mut v, &cfg()).unwrap();
    v.rebuild_derived().unwrap();

    let (seed_raw, target_session): (String, String) = v
        .conn()
        .query_row(
            "SELECT raw_record_id, to_id FROM edges WHERE edge_type='handoff'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("handoff edge");
    assert_ne!(
        target_session, origin_session,
        "the edge must point at the seeded (pi) session, not the origin"
    );
    let seed_event: String = v
        .conn()
        .query_row(
            "SELECT id FROM events WHERE raw_record_id=?1 LIMIT 1",
            [&seed_raw],
            |r| r.get(0),
        )
        .unwrap();
    let seed_docs_before: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM search_docs WHERE event_id=?1",
            [&seed_event],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        seed_docs_before > 0,
        "the seed event should be searchable before deletion"
    );

    let plan = v
        .delete_by_provenance_with_opts(&origin_raw, false, None)
        .unwrap();
    assert_eq!(
        plan.get("handoff_descendants_affected")
            .and_then(|x| x.as_i64()),
        Some(1),
        "the plan must report the descendant seed: {plan}"
    );

    let (state, payload): (String, String) = v
        .conn()
        .query_row(
            "SELECT parse_state, payload_json FROM raw_records WHERE id=?1",
            [&seed_raw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(state, "excluded", "the seed raw must be excluded");
    assert!(
        payload.contains("tombstoned"),
        "the seed payload must be redacted: {payload}"
    );

    let tomb: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM tombstones WHERE entity_id=?1",
            [&seed_raw],
            |r| r.get(0),
        )
        .unwrap();
    assert!(tomb >= 1, "the seed must be tombstoned");

    // Rebuild must not resurrect the seed event's searchable content.
    v.rebuild_derived().unwrap();
    let seed_docs_after: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM search_docs WHERE event_id=?1",
            [&seed_event],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        seed_docs_after, 0,
        "rebuild must not resurrect a cascaded seed's search doc"
    );
    let seed_fts_after: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM search_fts WHERE event_id=?1",
            [&seed_event],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        seed_fts_after, 0,
        "rebuild must not resurrect a cascaded seed's FTS row"
    );
    let _ = target_session;
}

/// A message that merely *quotes* the marker mid-text is not a handoff. Real
/// data (a conversation discussing the marker format) produced false-positive
/// edges before detection was restricted to a string that begins with it.
#[test]
fn a_quoted_marker_mid_text_is_not_a_handoff() {
    let src = tempdir().unwrap();
    let dir = src.path().join("pi");
    std::fs::create_dir_all(&dir).unwrap();
    // The marker appears inside the message, not at its start.
    let body = format!(
        r#"{{"type":"session","version":3,"id":"pi-quote-1","timestamp":"2026-07-01T12:00:00.000Z"}}
{{"type":"message","id":"m1","role":"user","sessionId":"pi-quote-1","content":"the seed begins with `[trace-vault:handoff v1 pack={PACK} origin=sess_x logical=ls_1]` on its own line"}}
"#
    );
    std::fs::write(dir.join("session.jsonl"), body).unwrap();
    let (_vault_dir, v) = ingest_root(src.path());
    let n: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM edges WHERE edge_type='handoff'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "a quoted marker must not create a handoff edge");
}

/// An explicit origin selector wins over a logical-session tag: the tag is
/// recorded on the pack but must not drag in every session sharing it. (Found
/// live: a handoff given both `--from` and a logical id produced a marker whose
/// `origin=` was an arbitrary sibling segment.)
#[test]
fn an_explicit_origin_selector_is_not_widened_by_a_logical_tag() {
    let src = tempdir().unwrap();
    write_grok_session(src.path()); // explicit origin, provider grok
    write_pi_seed(src.path(), "sess_origin"); // seeded session tagged ls_abc
    let (_vault_dir, v) = ingest_root(src.path());

    let spec = tv_domain::context_pack::ContextPackSpec {
        native_sessions: vec![tv_domain::context_pack::NativeSessionRef {
            provider: "grok".into(),
            native_session_id: "grok-sess-1".into(),
        }],
        logical_session_id: Some("ls_abc".into()),
        ..Default::default()
    };
    let pack = v.build_context_pack(&spec).unwrap();
    assert_eq!(
        pack.origin.segments.len(),
        1,
        "the logical tag must not widen the explicit origin: {:?}",
        pack.origin.segments
    );
    assert_eq!(pack.origin.segments[0].harness, "grok");
    // The tag is still recorded on the pack itself.
    assert_eq!(pack.logical_session_id.as_deref(), Some("ls_abc"));
}
