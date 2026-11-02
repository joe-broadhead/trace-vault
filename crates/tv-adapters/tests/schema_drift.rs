//! Schema checks against the installed harness versions on 2026-10-20.
//! Fixtures here are synthetic. They lock the shapes those versions write.

use std::path::PathBuf;
use tv_adapters::providers::{
    CodexAdapter, GrokAdapter, HermesAdapter, OpenClawAdapter, OpenCodeAdapter, PiAdapter,
};
use tv_adapters::sdk::{Adapter, AdapterContext, JsonlLine};
use tv_domain::canonical::CanonicalEntity;
use tv_domain::hash::ContentHash;
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};

fn ctx(provider: &str, path: PathBuf, kind: SourceKind) -> AdapterContext {
    AdapterContext {
        installation_id: "inst".into(),
        source: SourceObject {
            id: format!("src_{provider}"),
            installation_id: "inst".into(),
            provider: provider.into(),
            kind,
            path: path.clone(),
            portable_path: path.display().to_string(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        },
        ingest_run_id: "run".into(),
        parser_version: "0.2.1".into(),
        read_path: path,
    }
}

fn line(text: &str) -> JsonlLine {
    let bytes = text.as_bytes().to_vec();
    JsonlLine {
        byte_start: 0,
        byte_end: bytes.len() as u64,
        content_hash: ContentHash::sha256_bytes(&bytes),
        line_bytes: bytes,
    }
}

fn tool_statuses(ems: &[tv_domain::canonical::CanonicalEmission]) -> Vec<(String, Option<String>)> {
    ems.iter()
        .filter_map(|e| match &e.entity {
            CanonicalEntity::ToolExecution(t) => Some((t.status.clone(), t.tool_name.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn pi_1_3_pairs_nested_message_tool_calls() {
    let text = r#"{"type":"message","id":"m2","timestamp":"2026-10-20T00:00:00Z","message":{"role":"assistant","content":[{"type":"toolCall","id":"call-1","name":"read"}]}}"#;
    let adapter = PiAdapter;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "pi",
                PathBuf::from("/tmp/pi/session.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(text),
        )
        .unwrap();
    let got = tool_statuses(&ems);
    assert!(
        got.iter()
            .any(|(s, n)| s == "called" && n.as_deref() == Some("read")),
        "{got:?}"
    );
    let result =
        r#"{"type":"message","id":"m3","message":{"role":"toolResult","toolCallId":"call-1"}}"#;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "pi",
                PathBuf::from("/tmp/pi/session.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(result),
        )
        .unwrap();
    assert!(tool_statuses(&ems).iter().any(|(s, _)| s == "result"));
}

#[test]
fn codex_pairs_custom_and_tool_search_calls() {
    let adapter = CodexAdapter;
    let call = r#"{"timestamp":"2026-10-20T00:00:00Z","type":"response_item","payload":{"type":"custom_tool_call","call_id":"c1","name":"apply_patch"}}"#;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "codex",
                PathBuf::from("/tmp/codex/rollout.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(call),
        )
        .unwrap();
    assert!(tool_statuses(&ems)
        .iter()
        .any(|(s, n)| s == "called" && n.as_deref() == Some("apply_patch")));
    let out = r#"{"timestamp":"2026-10-20T00:00:01Z","type":"response_item","payload":{"type":"tool_search_output","call_id":"c1"}}"#;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "codex",
                PathBuf::from("/tmp/codex/rollout.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(out),
        )
        .unwrap();
    assert!(tool_statuses(&ems).iter().any(|(s, _)| s == "result"));
}

#[test]
fn grok_1_0_50_pairs_tool_completed_and_chat_history() {
    let adapter = GrokAdapter;
    let done = r#"{"ts":"2026-10-20T00:00:00Z","type":"tool_completed","session_id":"s","tool_call_id":"tc1","tool_name":"bash"}"#;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "grok",
                PathBuf::from("/tmp/.grok/sessions/s/events.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(done),
        )
        .unwrap();
    assert!(tool_statuses(&ems).iter().any(|(s, _)| s == "result"));
    let chat = r#"{"role":"assistant","session_id":"s","tool_calls":[{"id":"tc2","name":"read"}]}"#;
    let (_raw, ems) = adapter
        .normalize_jsonl(
            &ctx(
                "grok",
                PathBuf::from("/tmp/.grok/sessions/s/chat_history.jsonl"),
                SourceKind::JsonlFile,
            ),
            &line(chat),
        )
        .unwrap();
    assert!(tool_statuses(&ems)
        .iter()
        .any(|(s, n)| s == "called" && n.as_deref() == Some("read")));
}

#[test]
fn opencode_v2_parent_id_is_the_session_parent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            fork_session_id TEXT,
            directory TEXT,
            title TEXT,
            time_created INTEGER,
            time_updated INTEGER,
            version TEXT,
            model TEXT
        );
        INSERT INTO session_v2 (id, parent_id, title) VALUES ('child', 'root', 't');",
    )
    .unwrap();
    drop(conn);
    let adapter = OpenCodeAdapter;
    let (_raws, ems, _) = adapter
        .read_sqlite_batch(
            &ctx("opencode", path, SourceKind::SqliteDb),
            &SourceCursor::start(),
            10,
        )
        .unwrap();
    let parent = tv_adapters::providers::common::session_id("inst", "opencode", "root");
    let child = tv_adapters::providers::common::session_id("inst", "opencode", "child");
    let found = ems.iter().any(|e| match &e.entity {
        CanonicalEntity::Session(s) => {
            s.id == child && s.parent_session_id.as_deref() == Some(parent.as_str())
        }
        _ => false,
    });
    assert!(found, "{ems:?}");
}

#[test]
fn openclaw_subagent_run_is_its_own_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("openclaw.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE subagent_runs (
            id TEXT,
            parent_session_id TEXT,
            status TEXT,
            meta_json TEXT
         );
         INSERT INTO subagent_runs (id, parent_session_id, status) VALUES ('run-1', 'parent-1', 'ok');",
    )
    .unwrap();
    drop(conn);
    let adapter = OpenClawAdapter;
    let (_raws, ems, _) = adapter
        .read_sqlite_batch(
            &ctx("openclaw", path, SourceKind::SqliteDb),
            &SourceCursor::start(),
            10,
        )
        .unwrap();
    let run = tv_adapters::providers::common::session_id("inst", "openclaw", "run-1");
    let parent = tv_adapters::providers::common::session_id("inst", "openclaw", "parent-1");
    let found = ems.iter().any(|e| match &e.entity {
        CanonicalEntity::Session(s) => {
            s.id == run
                && s.native_session_id.as_deref() == Some("run-1")
                && s.parent_session_id.as_deref() == Some(parent.as_str())
        }
        _ => false,
    });
    assert!(found, "{ems:?}");
}

fn openclaw_replay_handoff_origins(rows: &[(&str, &str, &str)]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("openclaw.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "CREATE TABLE acp_replay_events (
            session_id TEXT,
            seq INTEGER,
            type TEXT,
            payload TEXT
         )",
        [],
    )
    .unwrap();
    for (seq, (sess, ty, payload)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO acp_replay_events (session_id, seq, type, payload) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![sess, seq as i64 + 1, ty, payload],
        )
        .unwrap();
    }
    drop(conn);
    let (_raws, ems, _) = OpenClawAdapter
        .read_sqlite_batch(
            &ctx("openclaw", path, SourceKind::SqliteDb),
            &SourceCursor::start(),
            10,
        )
        .unwrap();
    ems.iter()
        .filter_map(|e| match &e.entity {
            CanonicalEntity::Edge(edge) if edge.edge_type == "handoff" => {
                Some(edge.from_id.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn openclaw_sqlite_replay_reads_a_leading_handoff_marker() {
    let seed =
        r#"{"text":"[trace-vault:handoff v1 pack=cp_abc origin=sess_origin logical=ls_1]\nhello"}"#;
    assert_eq!(
        openclaw_replay_handoff_origins(&[("sess", "user", seed)]),
        vec!["sess_origin".to_string()]
    );
}

#[test]
fn openclaw_replay_marker_outside_the_first_user_prompt_is_ignored() {
    let forged =
        r#"{"text":"[trace-vault:handoff v1 pack=cp_abc origin=sess_forged logical=ls_x]\nhi"}"#;
    // Tool output and assistant text are not the user's prompt.
    assert!(openclaw_replay_handoff_origins(&[
        ("sess", "tool_result", forged),
        ("sess", "assistant", forged),
    ])
    .is_empty());
    // A later user prompt is not the session's first.
    assert!(openclaw_replay_handoff_origins(&[
        ("sess", "user", r#"{"text":"hello"}"#),
        ("sess", "user", forged),
    ])
    .is_empty());
}

#[test]
fn hermes_reads_real_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_version (version INTEGER);
         INSERT INTO schema_version (version) VALUES (31);
         CREATE TABLE sessions (
            id TEXT PRIMARY KEY,
            parent_session_id TEXT,
            model TEXT,
            started_at REAL,
            ended_at REAL,
            title TEXT,
            cwd TEXT,
            message_count INTEGER,
            tool_call_count INTEGER
         );
         INSERT INTO sessions (id, started_at, ended_at) VALUES ('s1', 1710000000.0, 1710000005.0);
         CREATE TABLE messages (
            id INTEGER PRIMARY KEY,
            session_id TEXT,
            role TEXT,
            content TEXT,
            tool_call_id TEXT,
            tool_calls TEXT,
            tool_name TEXT,
            timestamp REAL NOT NULL,
            finish_reason TEXT,
            active INTEGER
         );
         INSERT INTO messages (id, session_id, role, timestamp) VALUES (1, 's1', 'user', 1710000001.0);",
    )
    .unwrap();
    drop(conn);
    let adapter = HermesAdapter;
    let (raws, ems, _) = adapter
        .read_sqlite_batch(
            &ctx("hermes", path, SourceKind::SqliteDb),
            &SourceCursor::start(),
            10,
        )
        .unwrap();
    assert!(!raws.is_empty());
    let expect = chrono::DateTime::from_timestamp(1_710_000_000, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let started = ems.iter().find_map(|e| match &e.entity {
        CanonicalEntity::Session(s) => s
            .metadata
            .get("started_at")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        _ => None,
    });
    assert_eq!(started.as_deref(), Some(expect.as_str()));
    let occurred = ems.iter().find_map(|e| match &e.entity {
        CanonicalEntity::Event(ev) => ev.occurred_at.clone(),
        _ => None,
    });
    let message_at = chrono::DateTime::from_timestamp(1_710_000_001, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert_eq!(occurred.as_deref(), Some(message_at.as_str()));
}
