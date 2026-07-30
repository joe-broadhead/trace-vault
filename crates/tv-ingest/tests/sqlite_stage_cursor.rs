//! Empty SQLite stage transitions must commit cursor (OpenCode/Hermes pattern).

use tempfile::tempdir;
use tv_domain::source::SourceCursor;
use tv_store::Vault;

/// commit_batch with empty records still advances cursor (stage transition).
#[test]
fn empty_batch_commits_cursor_stage_transition() {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
    let install = v.ensure_install_uuid().unwrap();
    let mut inst = inst;
    inst.id = install;
    v.upsert_installation(&inst).unwrap();
    let src = tv_domain::source::SourceObject {
        id: "src_stage".into(),
        installation_id: inst.id.clone(),
        provider: "opencode".into(),
        kind: tv_domain::source::SourceKind::SqliteDb,
        path: dir.path().join("x.db"),
        portable_path: "x.db".into(),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let before = SourceCursor {
        position: "session:0".into(),
        generation: 1,
        content_fingerprint: None,
    };
    let after = SourceCursor {
        position: "message:0".into(),
        generation: 1,
        content_fingerprint: None,
    };
    // Persist cursor-only stage transition with no unpaid raws.
    v.commit_batch(&run, &src.id, 0, &before, &after, &[], &[], 1024)
        .unwrap();
    assert_eq!(v.get_cursor(&src.id).unwrap().position, "message:0");
}
