//! Encryption at rest through the real pipeline (ADR 0012): with encryption on,
//! an oversized record leaves no plaintext in `vault.sqlite3`, and every reader
//! (verify, Context Pack, reproject, restore) resolves it through the blob.

use std::path::{Path, PathBuf};
use tempfile::tempdir;
use tv_domain::context_pack::{ContextPackSpec, NativeSessionRef};
use tv_ingest::{ingest, reproject_compare, IngestConfig};
use tv_store::keys::KeySource;
use tv_store::Vault;

const MARKER: &str = "ENCRYPTED-AT-REST-MARKER-0d9b";
const THRESHOLD: usize = 512;

fn fixture_session() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/providers/claude-code/session.jsonl")
}

/// A Claude Code session whose last turn and tool output are oversized.
fn write_session(root: &Path) {
    let dir = root.join("claude-home");
    std::fs::create_dir_all(&dir).unwrap();
    let mut body = std::fs::read_to_string(fixture_session()).unwrap();
    let padding = "p".repeat(4096);
    let lines = [
        serde_json::json!({
            "parentUuid": "u2", "isSidechain": false, "type": "user", "uuid": "u3",
            "sessionId": "claude-sess-1", "timestamp": "2026-07-01T12:00:04.000Z",
            "message": {"role": "user", "content": format!("{MARKER} please summarise {padding}")}
        }),
        serde_json::json!({
            "parentUuid": "u3", "isSidechain": false, "type": "assistant", "uuid": "a3",
            "sessionId": "claude-sess-1", "timestamp": "2026-07-01T12:00:05.000Z",
            "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": "toolu_9", "name": "Bash", "input": {"command": "cat notes"}}
            ]}
        }),
        serde_json::json!({
            "parentUuid": "a3", "isSidechain": false, "type": "user", "uuid": "u4",
            "sessionId": "claude-sess-1", "timestamp": "2026-07-01T12:00:06.000Z",
            "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_9", "content": format!("{MARKER} {padding}")}
            ]}
        }),
    ];
    for l in lines {
        body.push_str(&l.to_string());
        body.push('\n');
    }
    std::fs::write(dir.join("session.jsonl"), body).unwrap();
}

fn encrypted_vault(base: &Path) -> Vault {
    let mut v = Vault::init(base.join("vault")).unwrap();
    v.enable_encryption(KeySource::File {
        path: base.join("keys-outside").join("vault.key"),
    })
    .unwrap();
    write_session(base);
    let cfg = IngestConfig {
        roots: vec![base.join("claude-home")],
        inline_threshold: THRESHOLD,
        ..Default::default()
    };
    let out = ingest(&mut v, &cfg).expect("ingest");
    assert!(out.stats.inserted > 0);
    v.rebuild_derived().unwrap();
    v
}

/// Every file of the database and every text cell of every table.
fn plaintext_hits(v: &Vault, needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    v.conn()
        .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
        .unwrap();
    for name in ["vault.sqlite3", "vault.sqlite3-wal"] {
        if let Ok(bytes) = std::fs::read(v.root.join(name)) {
            if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                hits.push(name.to_string());
            }
        }
    }
    let tables: Vec<String> = v
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for t in tables {
        let mut stmt = v.conn().prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let cols = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..cols {
                if let rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) =
                    row.get_ref(i).unwrap()
                {
                    if String::from_utf8_lossy(b).contains(needle) {
                        hits.push(format!("table {t}"));
                    }
                }
            }
        }
    }
    hits.dedup();
    hits
}

#[test]
fn encrypted_ingest_keeps_no_plaintext_and_readers_decrypt() {
    let base = tempdir().unwrap();
    let v = encrypted_vault(base.path());

    assert_eq!(plaintext_hits(&v, MARKER), Vec::<String>::new());
    let sealed: i64 = v
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM events WHERE payload_sealed=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        sealed >= 2,
        "the oversized user turn and tool output are sealed"
    );

    let rep = v.verify().unwrap();
    assert!(rep.ok, "{:?}", rep.notes);
    assert_eq!(rep.sealed_payload_issues, 0);

    let reproject = reproject_compare(&v).unwrap();
    assert!(reproject.ok, "{:?}", reproject.mismatches);

    let pack = v
        .build_context_pack(&ContextPackSpec {
            native_sessions: vec![NativeSessionRef {
                provider: "claude-code".into(),
                native_session_id: "claude-sess-1".into(),
            }],
            ..Default::default()
        })
        .unwrap();
    assert!(
        pack.turns.iter().any(|t| t.text.contains(MARKER)),
        "the pack reads the sealed turn through the key"
    );
}

#[test]
fn restore_onto_existing_root_with_reproject_gate_keeps_the_key() {
    let base = tempdir().unwrap();
    let v = encrypted_vault(base.path());
    let bak = v
        .backup_to(&base.path().join("bak"), Default::default())
        .unwrap();
    drop(v);

    let helper = Vault::init(base.path().join("helper")).unwrap();
    let rep = helper
        .restore_from_with_reproject(&bak.path, &base.path().join("vault"), |staged| {
            let r = reproject_compare(staged).map_err(tv_store::vault::StoreError::Invalid)?;
            if r.ok {
                Ok(())
            } else {
                Err(tv_store::vault::StoreError::Invalid(format!(
                    "{:?}",
                    r.mismatches
                )))
            }
        })
        .unwrap();
    assert!(rep.replaced_tree.is_some());
    // The key lives outside the vault, so nothing was copied and nothing lost.
    assert_eq!(rep.key_copied_from, None);
    assert!(base.path().join("keys-outside/vault.key").exists());
    let restored = Vault::open(base.path().join("vault")).unwrap();
    assert!(restored.verify().unwrap().ok);
    assert_eq!(plaintext_hits(&restored, MARKER), Vec::<String>::new());
}
