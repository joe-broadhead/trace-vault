//! SQL migrations for the trace-vault schema, applied in order by `migrate`.
//! A shipped migration is never edited; a schema change is a new one.

pub const MIGRATION_V1: &str = r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS installations (
    id TEXT PRIMARY KEY NOT NULL,
    fingerprint TEXT NOT NULL,
    hostname TEXT,
    username TEXT,
    roots_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS source_objects (
    id TEXT PRIMARY KEY NOT NULL,
    installation_id TEXT NOT NULL REFERENCES installations(id),
    provider TEXT NOT NULL,
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    portable_path TEXT NOT NULL,
    schema_fingerprint TEXT,
    generation INTEGER NOT NULL DEFAULT 0,
    size_bytes INTEGER,
    mtime_ms INTEGER,
    UNIQUE(installation_id, provider, path)
);

CREATE TABLE IF NOT EXISTS source_cursors (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES source_objects(id),
    position TEXT NOT NULL,
    generation INTEGER NOT NULL,
    content_fingerprint TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ingest_runs (
    id TEXT PRIMARY KEY NOT NULL,
    state TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    stats_json TEXT NOT NULL,
    error TEXT,
    config_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ingest_batches (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL REFERENCES ingest_runs(id),
    source_id TEXT NOT NULL REFERENCES source_objects(id),
    batch_index INTEGER NOT NULL,
    cursor_before TEXT NOT NULL,
    cursor_after TEXT NOT NULL,
    stats_json TEXT NOT NULL,
    committed_at TEXT NOT NULL,
    UNIQUE(run_id, source_id, batch_index)
);

CREATE TABLE IF NOT EXISTS snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL REFERENCES source_objects(id),
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL,
    notes TEXT
);

CREATE TABLE IF NOT EXISTS schema_observations (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL REFERENCES source_objects(id),
    fingerprint TEXT NOT NULL,
    provider TEXT NOT NULL,
    details_json TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    UNIQUE(source_id, fingerprint)
);

CREATE TABLE IF NOT EXISTS blobs (
    hash_algo TEXT NOT NULL,
    hash_hex TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    compression TEXT,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (hash_algo, hash_hex)
);

CREATE TABLE IF NOT EXISTS raw_records (
    id TEXT PRIMARY KEY NOT NULL,
    installation_id TEXT NOT NULL,
    source_id TEXT NOT NULL REFERENCES source_objects(id),
    coordinate TEXT NOT NULL,
    content_hash_algo TEXT NOT NULL,
    content_hash_hex TEXT NOT NULL,
    native_type TEXT NOT NULL,
    parse_state TEXT NOT NULL,
    parse_reason TEXT,
    snapshot_id TEXT,
    native_id TEXT,
    schema_fingerprint TEXT,
    parser_version TEXT NOT NULL,
    ingest_run_id TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    payload_kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    native_json TEXT,
    UNIQUE(source_id, coordinate, content_hash_hex)
);

CREATE INDEX IF NOT EXISTS idx_raw_source ON raw_records(source_id);
CREATE INDEX IF NOT EXISTS idx_raw_state ON raw_records(parse_state);
CREATE INDEX IF NOT EXISTS idx_raw_hash ON raw_records(content_hash_hex);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY NOT NULL,
    provider TEXT NOT NULL,
    native_session_id TEXT,
    parent_session_id TEXT,
    started_at TEXT,
    ended_at TEXT,
    metadata_json TEXT NOT NULL,
    raw_record_id TEXT NOT NULL REFERENCES raw_records(id)
);

CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    sequence INTEGER,
    event_type TEXT NOT NULL,
    native_type TEXT NOT NULL,
    occurred_at TEXT,
    content_hash_algo TEXT NOT NULL,
    content_hash_hex TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    parent_event_id TEXT,
    raw_record_id TEXT NOT NULL REFERENCES raw_records(id)
);

CREATE INDEX IF NOT EXISTS idx_events_session ON events(session_id, sequence);

CREATE TABLE IF NOT EXISTS edges (
    id TEXT PRIMARY KEY NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_type TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    raw_record_id TEXT NOT NULL REFERENCES raw_records(id)
);

CREATE TABLE IF NOT EXISTS tool_executions (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL,
    call_event_id TEXT,
    result_event_id TEXT,
    tool_name TEXT,
    status TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    raw_record_id TEXT NOT NULL REFERENCES raw_records(id)
);

CREATE TABLE IF NOT EXISTS occurrences (
    id TEXT PRIMARY KEY NOT NULL,
    canonical_event_id TEXT NOT NULL,
    raw_record_id TEXT NOT NULL REFERENCES raw_records(id),
    context TEXT NOT NULL,
    is_copied_ancestry INTEGER NOT NULL DEFAULT 0,
    UNIQUE(canonical_event_id, raw_record_id)
);

CREATE TABLE IF NOT EXISTS quarantine (
    raw_record_id TEXT PRIMARY KEY NOT NULL REFERENCES raw_records(id),
    reason TEXT NOT NULL,
    details_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS process_locks (
    name TEXT PRIMARY KEY NOT NULL,
    holder TEXT NOT NULL,
    acquired_at TEXT NOT NULL
);
"#;

/// Schema v2 — identity, lineage, derived semantics, search (M3).
pub const MIGRATION_V2: &str = r#"
CREATE TABLE IF NOT EXISTS branches (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    native_branch_id TEXT,
    parent_branch_id TEXT,
    head_event_id TEXT,
    is_active INTEGER NOT NULL DEFAULT 0,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    raw_record_id TEXT
);
CREATE INDEX IF NOT EXISTS idx_branches_session ON branches(session_id);

CREATE TABLE IF NOT EXISTS correlations (
    id TEXT PRIMARY KEY NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    correlation_type TEXT NOT NULL,
    confidence REAL NOT NULL,
    evidence_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(from_id, to_id, correlation_type)
);

CREATE TABLE IF NOT EXISTS turns (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    sequence INTEGER,
    started_at TEXT,
    ended_at TEXT,
    duration_ms INTEGER,
    user_event_id TEXT,
    assistant_event_id TEXT,
    status TEXT NOT NULL DEFAULT 'unknown',
    confidence REAL NOT NULL DEFAULT 1.0,
    summary TEXT,
    derivation_version TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS idx_turns_session ON turns(session_id);

CREATE TABLE IF NOT EXISTS usage_records (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT,
    event_id TEXT,
    provider TEXT,
    model TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    reasoning_tokens INTEGER,
    native_cost REAL,
    estimated_cost REAL,
    currency TEXT,
    pricing_snapshot_id TEXT,
    raw_record_id TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS pricing_snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    effective_from TEXT NOT NULL,
    effective_to TEXT,
    currency TEXT NOT NULL DEFAULT 'USD',
    input_per_mtok REAL,
    output_per_mtok REAL,
    cache_read_per_mtok REAL,
    cache_write_per_mtok REAL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    UNIQUE(provider, model, effective_from)
);

CREATE TABLE IF NOT EXISTS repositories (
    id TEXT PRIMARY KEY NOT NULL,
    canonical_remote TEXT,
    name TEXT,
    root_fingerprint TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS repository_locations (
    id TEXT PRIMARY KEY NOT NULL,
    repository_id TEXT NOT NULL REFERENCES repositories(id),
    installation_id TEXT,
    local_path TEXT,
    portable_path TEXT,
    branch TEXT,
    commit_hash TEXT,
    first_seen TEXT,
    last_seen TEXT
);

CREATE TABLE IF NOT EXISTS file_effects (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT,
    event_id TEXT,
    repository_id TEXT,
    path TEXT NOT NULL,
    portable_path TEXT,
    effect_type TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    raw_record_id TEXT
);

CREATE TABLE IF NOT EXISTS derivation_runs (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    version TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    status TEXT NOT NULL,
    stats_json TEXT NOT NULL DEFAULT '{}',
    error TEXT
);

CREATE TABLE IF NOT EXISTS vault_config (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(
    doc_id UNINDEXED,
    session_id UNINDEXED,
    event_id UNINDEXED,
    kind UNINDEXED,
    title,
    body,
    tokenize = 'porter'
);

CREATE TABLE IF NOT EXISTS search_docs (
    doc_id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT,
    event_id TEXT,
    kind TEXT NOT NULL,
    title TEXT,
    body_redacted TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// Schema v3 — security, audit, tombstones, encryption metadata (M4).
pub const MIGRATION_V3: &str = r#"
CREATE TABLE IF NOT EXISTS tombstones (
    id TEXT PRIMARY KEY NOT NULL,
    entity_kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    provenance_json TEXT NOT NULL DEFAULT '{}',
    UNIQUE(entity_kind, entity_id)
);

CREATE TABLE IF NOT EXISTS audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    action TEXT NOT NULL,
    actor TEXT NOT NULL DEFAULT 'local',
    details_json TEXT NOT NULL DEFAULT '{}',
    redacted INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS encryption_meta (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS path_allowlist (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path_prefix TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tombstones_kind ON tombstones(entity_kind);
CREATE INDEX IF NOT EXISTS idx_audit_at ON audit_log(at);
"#;

/// Schema v4 — observation manifests, blob delete outbox (formalize integrity tables).
pub const MIGRATION_V4: &str = r#"
CREATE TABLE IF NOT EXISTS source_observation_manifests (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL,
    generation INTEGER NOT NULL,
    kind TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    content_hash_hex TEXT NOT NULL,
    observed_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_src_obs_manifest
  ON source_observation_manifests(source_id, generation);

CREATE TABLE IF NOT EXISTS blob_delete_outbox (
    hash_hex TEXT PRIMARY KEY NOT NULL,
    path TEXT,
    state TEXT NOT NULL,
    enqueued_at TEXT NOT NULL,
    last_error TEXT
);
CREATE INDEX IF NOT EXISTS idx_blob_outbox_state ON blob_delete_outbox(state);
"#;

/// v5: a covering index so `MAX(occurred_at) WHERE session_id = ?` (the
/// recency key `list_sessions` orders by) is a single index seek rather than a
/// scan of every event for the session.
pub const MIGRATION_V5: &str = r#"
CREATE INDEX IF NOT EXISTS idx_events_session_occurred
  ON events(session_id, occurred_at);
"#;

/// v6: one change version per native SQLite row that ingest has read, so a
/// pass re-reads only rows updated in place. Versions used to ride in the
/// cursor fingerprint and were copied into every `ingest_batches` row.
pub const MIGRATION_V6: &str = r#"
CREATE TABLE IF NOT EXISTS source_row_versions (
    source_id TEXT NOT NULL REFERENCES source_objects(id),
    generation INTEGER NOT NULL,
    table_name TEXT NOT NULL,
    native_rowid INTEGER NOT NULL,
    version BLOB NOT NULL,
    PRIMARY KEY (source_id, generation, table_name, native_rowid)
) WITHOUT ROWID;
"#;

/// v7: drop tables that nothing uses. `snapshots` and `process_locks` were
/// never written (SQLite snapshots are files under `$VAULT/snapshots`, and the
/// writer lock is `vault.lock`). `path_allowlist` was never written (path
/// policy lives in `vault_config`). `schema_observations` was written on every
/// ingest but never read.
pub const MIGRATION_V7: &str = r#"
DROP TABLE IF EXISTS snapshots;
DROP TABLE IF EXISTS process_locks;
DROP TABLE IF EXISTS path_allowlist;
DROP TABLE IF EXISTS schema_observations;
"#;

/// v8: sealed-column flags for encrypted, blob-promoted records (ADR 0012). A
/// sealed row stores a stub instead of plaintext; readers open it through the
/// vault key. The flag, not the stub's shape, decides: a native payload that
/// happens to look like a stub is still plaintext.
pub const MIGRATION_V8: &str = r#"
ALTER TABLE events ADD COLUMN payload_sealed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tool_executions ADD COLUMN metadata_sealed INTEGER NOT NULL DEFAULT 0;
"#;
