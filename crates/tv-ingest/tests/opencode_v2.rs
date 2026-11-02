//! OpenCode 2 support: its `session_v2` / `session_message` tables live in
//! the same `opencode.db` as v1, or alone, and must be ingestible.
//!
//! Found live: an `opencode2`-seeded handoff session was invisible to the vault
//! (the adapter only read the v1 tables), so opencode2 could be a handoff
//! *target* but never an *origin*. A seed's marker must be the first line of
//! its first user message; a marker behind a quote is not a seed.
//!
//! An earlier version accepted a leading `"` because "OpenCode v2 stores the
//! seed user text with a leading quote". It does not. `session_message.data`
//! is a JSON column (`JSON.stringify` of the message, with the prompt in
//! `text`), and harness-relay sends the seed prompt verbatim, marker first.
//! The quote was the JSON string delimiter in the serialized row
//! (`"text":"[trace-vault:handoff …`), seen by the old adapter, which searched
//! serialized payloads. The adapter now parses `data` and reads `text`, so
//! that delimiter never reaches the marker check, and no quote is tolerated.

use tempfile::tempdir;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

const PACK: &str = "cp_0123456789abcdef0123456789abcdef";

fn write_grok_origin(root: &std::path::Path) {
    let dir = root.join("grok");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("events.jsonl"),
        "{\"ts\":\"2026-07-01T12:00:00.000Z\",\"type\":\"user_message\",\"session_id\":\"grok-sess-1\",\"text\":\"origin\"}\n",
    )
    .unwrap();
}

fn write_v2_store(root: &std::path::Path, origin_session: &str, before_marker: &str) {
    let dir = root.join("opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("opencode.db");
    let con = rusqlite::Connection::open(&db).unwrap();
    con.execute_batch(
        "CREATE TABLE session_v2 (
             id TEXT PRIMARY KEY, project_id TEXT, workspace_id TEXT,
             parent_id TEXT, fork_session_id TEXT, directory TEXT, title TEXT,
             agent TEXT, time_created INTEGER, time_updated INTEGER,
             version TEXT, model TEXT);
         CREATE TABLE session_message (
             id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER,
             time_created INTEGER, time_updated INTEGER, data TEXT);",
    )
    .unwrap();
    con.execute(
        "INSERT INTO session_v2(id, directory, title, time_created, time_updated, version)
         VALUES ('ses_v2_test', '/tmp/demo', 'handoff target', 1000, 1001, '0.0.0-beta')",
        [],
    )
    .unwrap();
    // `data` as OpenCode writes it: the message serialized as JSON.
    let user_text = format!(
        "{before_marker}[trace-vault:handoff v1 pack={PACK} origin={origin_session} logical=ls_v2]\n\ncarried context"
    );
    let user_data = serde_json::json!({"time": {"created": 1000}, "text": user_text}).to_string();
    let assistant_data =
        serde_json::json!({"content": [{"type": "text", "text": "ack"}]}).to_string();
    con.execute(
        "INSERT INTO session_message(id, session_id, type, seq, time_created, time_updated, data)
         VALUES ('msg_u', 'ses_v2_test', 'user', 1, 1000, 1000, ?1),
                ('msg_a', 'ses_v2_test', 'assistant', 2, 1001, 1001, ?2)",
        rusqlite::params![user_data, assistant_data],
    )
    .unwrap();
}

fn ingest_v2_seed(before_marker: &str) -> (tempfile::TempDir, Vault, String, String) {
    let src = tempdir().unwrap();
    write_grok_origin(src.path());
    let vault_dir = tempdir().unwrap();
    let mut v = Vault::init(vault_dir.path()).unwrap();
    let cfg = || IngestConfig {
        roots: vec![std::fs::canonicalize(src.path()).unwrap()],
        ..Default::default()
    };
    ingest(&mut v, &cfg()).unwrap();

    let origin_sid: String = v
        .conn()
        .query_row(
            "SELECT id FROM sessions WHERE native_session_id='grok-sess-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();

    // Now add the v2 store, pointing at the real origin vault session id.
    write_v2_store(src.path(), &origin_sid, before_marker);
    let out = ingest(&mut v, &cfg()).unwrap();

    // The v2 session resolves under the opencode provider.
    let v2_sid: String = v
        .conn()
        .query_row(
            "SELECT id FROM sessions WHERE native_session_id='ses_v2_test' AND provider='opencode'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|e| {
            let mut stmt = v
                .conn()
                .prepare("SELECT provider, native_session_id FROM sessions")
                .unwrap();
            let sessions: Vec<(String, Option<String>)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .filter_map(|x| x.ok())
                .collect();
            panic!(
                "v2 session must be ingested under provider opencode ({e}).\n\
                 sources_processed={}\n discoveries={:#?}\n errors={:#?}\n sessions={sessions:#?}",
                out.sources_processed, out.discoveries, out.errors
            )
        });

    (vault_dir, v, origin_sid, v2_sid)
}

#[test]
fn opencode_v2_session_ingests_and_links_its_handoff() {
    // As harness-relay renders the seed, and after leading whitespace.
    for before_marker in ["", "  \n"] {
        let (_dir, v, origin_sid, v2_sid) = ingest_v2_seed(before_marker);
        let (from, to): (String, String) = v
            .conn()
            .query_row(
                "SELECT from_id, to_id FROM edges WHERE edge_type='handoff'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_else(|e| panic!("{before_marker:?} before the marker: {e}"));
        assert_eq!(from, origin_sid);
        assert_eq!(to, v2_sid);
    }
}

/// A text value that really starts with a quote is quoting the marker, not
/// opening a seed. See the module note: OpenCode never adds that quote.
#[test]
fn a_marker_behind_a_quote_is_not_a_seed() {
    let (_dir, v, _, _) = ingest_v2_seed("\"");
    let edges: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM edges WHERE edge_type='handoff'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(edges, 0, "only whitespace may precede the marker");
}
