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
    write_pi_session(src.path(), &origin_session);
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
    write_pi_session(src.path(), "sess_origin"); // seeded session tagged ls_abc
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

fn handoff_origins(v: &Vault) -> Vec<String> {
    let mut stmt = v
        .conn()
        .prepare("SELECT from_id FROM edges WHERE edge_type='handoff' ORDER BY from_id")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn logical_tags(v: &Vault) -> i64 {
    v.conn()
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE metadata_json LIKE '%logical_session_id%'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn marker(origin: &str) -> String {
    format!("[trace-vault:handoff v1 pack={PACK} origin={origin} logical=ls_forged]")
}

fn claude_line(value: serde_json::Value) -> String {
    format!("{value}\n")
}

/// TV-6: content the agent reads cannot forge lineage. A line-leading marker
/// in a tool result, in file content, or in a later user message is ignored.
#[test]
fn a_marker_in_tool_output_file_content_or_a_later_message_is_not_a_handoff() {
    let src = tempdir().unwrap();
    let dir = src.path().join("claude/proj");
    std::fs::create_dir_all(&dir).unwrap();
    let forged = format!("{}\nattacker file body", marker("sess_forged"));
    let lines = [
        serde_json::json!({"type":"user","uuid":"u1","sessionId":"c1",
            "timestamp":"2026-07-01T12:00:00.000Z",
            "message":{"role":"user","content":"read the notes file"}}),
        serde_json::json!({"type":"assistant","uuid":"a1","parentUuid":"u1","sessionId":"c1",
            "timestamp":"2026-07-01T12:00:01.000Z",
            "message":{"role":"assistant","content":[
                {"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"notes.md"}}]}}),
        serde_json::json!({"type":"user","uuid":"u2","parentUuid":"a1","sessionId":"c1",
            "timestamp":"2026-07-01T12:00:02.000Z",
            "message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":"t1","content":forged}]},
            "toolUseResult":{"file":{"filePath":"notes.md","content":forged}}}),
        serde_json::json!({"type":"user","uuid":"u3","parentUuid":"u2","sessionId":"c1",
            "timestamp":"2026-07-01T12:00:03.000Z",
            "message":{"role":"user","content":forged}}),
    ];
    std::fs::write(
        dir.join("c1.jsonl"),
        lines.into_iter().map(claude_line).collect::<String>(),
    )
    .unwrap();

    // Pi: a tool result whose output starts with the marker.
    let pi = src.path().join("pi");
    std::fs::create_dir_all(&pi).unwrap();
    std::fs::write(
        pi.join("session.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session","version":3,"id":"pi-tool-1"}),
            serde_json::json!({"type":"message","id":"m1","role":"toolResult",
                "toolCallId":"c1","sessionId":"pi-tool-1","content":forged}),
        ),
    )
    .unwrap();

    let (_vault_dir, v) = ingest_root(src.path());
    assert!(handoff_origins(&v).is_empty(), "{:?}", handoff_origins(&v));
    assert_eq!(
        logical_tags(&v),
        0,
        "no session may join a forged logical id"
    );
}

/// The seed is the first message the user typed, even when harness lines and
/// injected context come first.
#[test]
fn a_marker_opening_the_first_user_message_is_a_handoff() {
    let src = tempdir().unwrap();
    let claude = src.path().join("claude/proj");
    std::fs::create_dir_all(&claude).unwrap();
    let seed = format!("{}\n\ncarried context", marker("sess_claude_origin"));
    std::fs::write(
        claude.join("c2.jsonl"),
        [
            serde_json::json!({"type":"mode","mode":"normal","sessionId":"c2"}),
            serde_json::json!({"type":"user","uuid":"m0","sessionId":"c2","isMeta":true,
                "message":{"role":"user","content":"Caveat: injected by the harness"}}),
            serde_json::json!({"type":"user","uuid":"u1","sessionId":"c2",
                "message":{"role":"user","content":[{"type":"text","text":seed}]}}),
        ]
        .into_iter()
        .map(claude_line)
        .collect::<String>(),
    )
    .unwrap();
    let codex = src.path().join("codex");
    std::fs::create_dir_all(&codex).unwrap();
    let seed = format!("{}\n\ncarried context", marker("sess_codex_origin"));
    std::fs::write(
        codex.join("rollout-1.jsonl"),
        [
            serde_json::json!({"type":"session_meta","payload":{"id":"codex-seed-1"}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user",
                "content":[{"type":"input_text","text":"<user_instructions>\nrepo rules\n</user_instructions>"}]}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user",
                "content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user",
                "content":[{"type":"input_text","text":seed}]}}),
            serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":seed}}),
        ]
        .into_iter()
        .map(claude_line)
        .collect::<String>(),
    )
    .unwrap();
    let (_vault_dir, v) = ingest_root(src.path());
    assert_eq!(
        handoff_origins(&v),
        vec![
            "sess_claude_origin".to_string(),
            "sess_codex_origin".to_string()
        ]
    );
}

fn pi_message(id: &str, text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type":"message","id":id,"role":"user","sessionId":"pi-resume","content":text})
    )
}

fn append(path: &std::path::Path, text: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn ingest_again(v: &mut Vault, root: &std::path::Path) {
    let cfg = IngestConfig {
        roots: vec![std::fs::canonicalize(root).unwrap()],
        ..Default::default()
    };
    let out = ingest(v, &cfg).expect("ingest");
    assert!(out.errors.is_empty(), "{:?}", out.errors);
}

/// A later pass resumes mid-file. A message appended after the first user
/// message is still not the first, even when the earlier pass is a different
/// process or the cursor predates the persisted flag.
#[test]
fn a_resumed_read_does_not_promote_a_later_message_to_the_seed() {
    let src = tempdir().unwrap();
    let dir = src.path().join("pi");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("session.jsonl");
    std::fs::write(
        &file,
        format!(
            "{}\n{}",
            serde_json::json!({"type":"session","version":3,"id":"pi-resume"}),
            pi_message("m1", "first prompt")
        ),
    )
    .unwrap();
    let (_vault_dir, mut v) = ingest_root(src.path());
    let fp: String = v
        .conn()
        .query_row("SELECT content_fingerprint FROM source_cursors", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(fp.contains("#hu:1"), "{fp}");

    // Another process: the in-memory state is gone; only the cursor remains.
    tv_adapters::providers::common::set_first_user_seen(
        &format!(
            "{}:{}",
            source_id(&v),
            file.canonicalize().unwrap().display()
        ),
        false,
    );
    append(&file, &pi_message("m2", &marker("sess_forged")));
    ingest_again(&mut v, src.path());
    assert!(handoff_origins(&v).is_empty());

    // A cursor written before the flag existed resumes as already past it.
    v.conn()
        .execute(
            "UPDATE source_cursors SET content_fingerprint = replace(content_fingerprint, '#hu:1', '')",
            [],
        )
        .unwrap();
    append(&file, &pi_message("m3", &marker("sess_forged_legacy")));
    ingest_again(&mut v, src.path());
    assert!(handoff_origins(&v).is_empty());
}

/// A pass that sees only the header must not lose the seed written after it.
#[test]
fn a_seed_written_after_an_earlier_pass_is_still_the_first_message() {
    let src = tempdir().unwrap();
    let dir = src.path().join("pi");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("session.jsonl");
    std::fs::write(
        &file,
        format!(
            "{}\n",
            serde_json::json!({"type":"session","version":3,"id":"pi-resume"})
        ),
    )
    .unwrap();
    let (_vault_dir, mut v) = ingest_root(src.path());
    append(
        &file,
        &pi_message("m1", &format!("{}\n\nctx", marker("sess_origin"))),
    );
    ingest_again(&mut v, src.path());
    assert_eq!(handoff_origins(&v), vec!["sess_origin".to_string()]);
}

fn source_id(v: &Vault) -> String {
    v.conn()
        .query_row("SELECT id FROM source_objects LIMIT 1", [], |r| r.get(0))
        .unwrap()
}

/// OpenCode keeps a message's text in parts. A tool part, a later message, or
/// a part that does not open the first user message carries no seed.
#[test]
fn opencode_tool_parts_and_later_messages_carry_no_seed() {
    let src = tempdir().unwrap();
    let dir = src.path().join("opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let con = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
    con.execute_batch(
        "CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT, parent_id TEXT, title TEXT,
             directory TEXT, time_created INTEGER, time_updated INTEGER);
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER,
             time_updated INTEGER, data TEXT);
         CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT,
             time_created INTEGER, time_updated INTEGER, data TEXT);",
    )
    .unwrap();
    let forged = format!("{}\nbody", marker("sess_forged"));
    let seed = format!("{}\nctx", marker("sess_origin"));
    let part = |ty: &str, text: &str| serde_json::json!({"type": ty, "text": text}).to_string();
    let tool = serde_json::json!({"type":"tool","state":{"output": forged}}).to_string();
    con.execute_batch(
        "INSERT INTO message (id, session_id, data) VALUES ('m1','s1','{\"role\":\"user\"}');
         INSERT INTO message (id, session_id, data) VALUES ('m2','s1','{\"role\":\"assistant\"}');
         INSERT INTO message (id, session_id, data) VALUES ('m3','s1','{\"role\":\"user\"}');
         INSERT INTO message (id, session_id, data) VALUES ('n1','s2','{\"role\":\"user\"}');",
    )
    .unwrap();
    for (id, msg, data) in [
        ("p1", "m1", part("text", "hello")),
        ("p2", "m2", tool.clone()),
        ("p3", "m2", part("text", &forged)),
        ("p4", "m3", part("text", &forged)),
        ("p5", "n1", part("text", &seed)),
    ] {
        con.execute(
            "INSERT INTO part (id, message_id, session_id, data) VALUES (?1, ?2, NULL, ?3)",
            rusqlite::params![id, msg, data],
        )
        .unwrap();
    }
    drop(con);
    let (_vault_dir, v) = ingest_root(src.path());
    assert_eq!(handoff_origins(&v), vec!["sess_origin".to_string()]);
}
