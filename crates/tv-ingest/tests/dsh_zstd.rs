//! dsh session logs are concatenated checksummed zstd frames. The plaintext
//! cursor must survive an append, and the native id comes from the header,
//! not from the decoded snapshot file name.

use std::io::Write;
use std::path::Path;
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn frame(plain: &[u8]) -> Vec<u8> {
    let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    enc.include_checksum(true).unwrap();
    enc.write_all(plain).unwrap();
    enc.finish().unwrap()
}

fn write_log(path: &Path, lines: &[&str]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = Vec::new();
    for line in lines {
        bytes.extend(frame(format!("{line}\n").as_bytes()));
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn zstd_header_id_is_the_session_and_an_append_keeps_the_prefix() {
    let root = tempfile::tempdir().unwrap();
    let dir = root
        .path()
        .join(".dsh/sessions/proj/sess-dir/session.v4.jsonl.zstd");
    write_log(
        &dir,
        &[
            r#"{"type":"session","version":4,"id":"hdr-1","createdAt":1710000000000,"isSeeded":false,"delegationDepth":0}"#,
            r#"{"type":"tool/call","seq":1,"time":1710000001000,"data":{"callId":"call-1","name":"read"}}"#,
        ],
    );
    let older = root
        .path()
        .join(".dsh/sessions/proj/sess-dir/session.v3.jsonl.zstd");
    write_log(
        &older,
        &[
            r#"{"type":"user/message","seq":99,"time":1,"data":{"message":{"role":"user","content":"stale"}}}"#,
        ],
    );

    let vault_dir = tempfile::tempdir().unwrap();
    let mut vault = Vault::init(vault_dir.path()).unwrap();
    let cfg = IngestConfig {
        roots: vec![root.path().to_path_buf()],
        ..IngestConfig::default()
    };
    let outcome = ingest(&mut vault, &cfg).unwrap();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let sessions = vault.list_sessions(10).unwrap();
    assert!(
        sessions
            .iter()
            .any(|s| s.native_session_id.as_deref() == Some("hdr-1")),
        "{sessions:?}"
    );
    assert!(
        sessions
            .iter()
            .all(|s| s.native_session_id.as_deref() != Some("sess-dir")),
        "directory id must not replace the header"
    );
    let db = vault_dir.path().join("vault.sqlite3");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let sources: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM source_objects WHERE path LIKE '%session.v3.jsonl.zstd'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(sources, 0, "an older generation is not a source");
    drop(conn);
    let snaps = std::fs::read_dir(vault_dir.path().join("snapshots"))
        .map(|rd| rd.count())
        .unwrap_or(0);
    assert_eq!(snaps, 0, "decoded snapshots must be removed");

    // Append one complete frame. The first two lines stay; generation does not reset.
    let mut extra = std::fs::read(&dir).unwrap();
    extra.extend(frame(
        br#"{"type":"tool/result","seq":2,"time":1710000002000,"data":{"message":{"toolCallId":"call-1"}}}"#,
    ));
    std::fs::write(&dir, extra).unwrap();
    let again = ingest(&mut vault, &cfg).unwrap();
    assert!(again.errors.is_empty(), "{:?}", again.errors);
    drop(vault);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let raws: i64 = conn
        .query_row("SELECT COUNT(*) FROM raw_records", [], |r| r.get(0))
        .unwrap();
    let generation: i64 = conn
        .query_row("SELECT generation FROM source_objects", [], |r| r.get(0))
        .unwrap();
    let paired: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tool_executions WHERE call_event_id IS NOT NULL AND result_event_id IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        (raws, generation, paired),
        (3, 1, 1),
        "an append keeps the plaintext prefix and pairs the tool"
    );
}

#[test]
fn bad_magic_fails_the_source() {
    let root = tempfile::tempdir().unwrap();
    let path = root
        .path()
        .join(".dsh/sessions/proj/bad/session.v4.jsonl.zstd");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"notzstd!!").unwrap();
    let vault_dir = tempfile::tempdir().unwrap();
    let mut vault = Vault::init(vault_dir.path()).unwrap();
    let outcome = ingest(
        &mut vault,
        &IngestConfig {
            roots: vec![root.path().to_path_buf()],
            ..IngestConfig::default()
        },
    )
    .unwrap();
    assert!(
        outcome.errors.iter().any(|e| e.contains("magic")),
        "{:?}",
        outcome.errors
    );
}
