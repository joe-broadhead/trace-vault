//! Claude Code subagent (sidechain) turns are their own sessions, linked to
//! the parent, and a session's events order by time before byte offset.

use serde_json::{json, Value};
use std::path::Path;
use tempfile::tempdir;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn write_lines(path: &Path, lines: &[Value]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(path, body).unwrap();
}

fn ingest_root(root: &Path) -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let out = ingest(
        &mut v,
        &IngestConfig {
            roots: vec![std::fs::canonicalize(root).unwrap()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    (dir, v)
}

fn session_row(v: &Vault, native: &str) -> (String, Option<String>) {
    v.conn()
        .query_row(
            "SELECT id, parent_session_id FROM sessions WHERE native_session_id=?1",
            [native],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or_else(|e| panic!("session {native}: {e}"))
}

fn event_uuids(v: &Vault, session: &str) -> Vec<String> {
    let mut stmt = v
        .conn()
        .prepare(
            "SELECT json_extract(payload_json, '$.uuid') FROM events
             WHERE session_id=?1 ORDER BY COALESCE(sequence, 0), id",
        )
        .unwrap();
    stmt.query_map([session], |r| r.get::<_, Option<String>>(0))
        .unwrap()
        .filter_map(|r| r.unwrap())
        .collect()
}

fn line(uuid: &str, ty: &str, ts: &str, extra: Value) -> Value {
    let mut v = json!({
        "type": ty,
        "uuid": uuid,
        "sessionId": "s1",
        "timestamp": ts,
        "message": {"role": ty, "content": format!("{uuid} text")},
    });
    if let (Value::Object(base), Value::Object(more)) = (&mut v, extra) {
        base.extend(more);
    }
    v
}

#[test]
fn subagent_turns_are_child_sessions_of_the_parent() {
    let src = tempdir().unwrap();
    let projects = src.path().join(".claude/projects");
    let side = json!({"isSidechain": true});
    // Parent log with an older inline sidechain (no agentId).
    write_lines(
        &projects.join("-proj/s1.jsonl"),
        &[
            line("u1", "user", "2026-07-01T12:00:00.000Z", json!({})),
            line("a1", "assistant", "2026-07-01T12:00:01.000Z", json!({})),
            line("iu", "user", "2026-07-01T12:00:02.000Z", side.clone()),
            line("ia", "assistant", "2026-07-01T12:00:03.000Z", side),
            line("u2", "user", "2026-07-01T12:00:09.000Z", json!({})),
        ],
    );
    // Current layout: one file per subagent.
    let agent = json!({"isSidechain": true, "agentId": "abc"});
    write_lines(
        &projects.join("-proj/s1/subagents/agent-abc.jsonl"),
        &[
            line("su", "user", "2026-07-01T12:00:04.000Z", agent.clone()),
            line("sa", "assistant", "2026-07-01T12:00:05.000Z", agent),
        ],
    );
    let (_dir, v) = ingest_root(&projects);

    let (parent, no_parent) = session_row(&v, "s1");
    assert_eq!(no_parent, None);
    assert_eq!(event_uuids(&v, &parent), vec!["u1", "a1", "u2"]);

    let (agent_sid, agent_parent) = session_row(&v, "s1/agent/abc");
    assert_eq!(agent_parent.as_deref(), Some(parent.as_str()));
    assert_eq!(event_uuids(&v, &agent_sid), vec!["su", "sa"]);

    let (inline_sid, inline_parent) = session_row(&v, "s1/sidechain");
    assert_eq!(inline_parent.as_deref(), Some(parent.as_str()));
    assert_eq!(event_uuids(&v, &inline_sid), vec!["iu", "ia"]);

    let report = v.verify().unwrap();
    assert_eq!(report.session_parent_orphans, 0, "{report:?}");
    assert_eq!(report.event_parent_orphans, 0, "{report:?}");
}

/// A subagent file read on its own still links to a parent session row.
#[test]
fn a_subagent_file_alone_still_has_its_parent() {
    let src = tempdir().unwrap();
    let projects = src.path().join(".claude/projects");
    let agent = json!({"isSidechain": true, "agentId": "solo"});
    write_lines(
        &projects.join("-proj/s1/subagents/agent-solo.jsonl"),
        &[line("su", "user", "2026-07-01T12:00:04.000Z", agent)],
    );
    let (_dir, v) = ingest_root(&projects);
    let (_, parent) = session_row(&v, "s1/agent/solo");
    assert!(parent.is_some());
    let report = v.verify().unwrap();
    assert_eq!(report.session_parent_orphans, 0, "{report:?}");
}

/// Lines of one session split across files order by time, not by each
/// file's unrelated byte offsets.
#[test]
fn a_session_split_across_files_orders_by_time() {
    let src = tempdir().unwrap();
    let projects = src.path().join(".claude/projects/-proj");
    // The early event sits late in its file, the later event at offset 0.
    let filler = json!({"type": "summary", "summary": "x".repeat(4096), "sessionId": "s1"});
    write_lines(
        &projects.join("a.jsonl"),
        &[
            filler,
            line("early", "user", "2026-07-01T12:00:00.000Z", json!({})),
        ],
    );
    write_lines(
        &projects.join("b.jsonl"),
        &[line(
            "later",
            "assistant",
            "2026-07-01T12:00:01.000Z",
            json!({}),
        )],
    );
    let (_dir, v) = ingest_root(src.path().join(".claude/projects").as_path());
    let (sid, _) = session_row(&v, "s1");
    let ordered: Vec<String> = event_uuids(&v, &sid)
        .into_iter()
        .filter(|u| u == "early" || u == "later")
        .collect();
    assert_eq!(ordered, vec!["early", "later"]);
}

/// Restore re-derives events from sealed raws. A raw sealed by an older parser
/// may have ids the current adapter no longer derives (the sidechain move), so
/// it gets the structural check instead of a false mismatch.
#[test]
fn reproject_tolerates_raws_sealed_by_an_older_parser() {
    let src = tempdir().unwrap();
    let projects = src.path().join(".claude/projects");
    write_lines(
        &projects.join("-proj/s1.jsonl"),
        &[line("u1", "user", "2026-07-01T12:00:00.000Z", json!({}))],
    );
    let (_dir, v) = ingest_root(&projects);
    assert!(tv_ingest::reproject_compare(&v).unwrap().ok);

    // Stored ids as an older parser derived them.
    v.conn()
        .execute("UPDATE events SET id = 'evt_older_' || id", [])
        .unwrap();
    let current = tv_ingest::reproject_compare(&v).unwrap();
    assert!(!current.ok, "a current-parser raw must still be compared");

    v.conn()
        .execute("UPDATE raw_records SET parser_version = '0.2.0'", [])
        .unwrap();
    let older = tv_ingest::reproject_compare(&v).unwrap();
    assert!(older.ok, "{older:?}");
    assert!(older.parser_drift > 0);
}
