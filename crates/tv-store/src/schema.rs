//! SQL for schema version 1.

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
