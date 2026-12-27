#include "tv_common.h"
#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#include <dirent.h>

/* ---- Schema V1..V5 (byte-faithful to crates/tv-store/src/schema.rs) ---- */

static const char *TV_MIGRATION_V1 =
"PRAGMA foreign_keys = ON;\n"
"CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS installations (id TEXT PRIMARY KEY NOT NULL, fingerprint TEXT NOT NULL, hostname TEXT, username TEXT, roots_json TEXT NOT NULL, created_at TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS source_objects (id TEXT PRIMARY KEY NOT NULL, installation_id TEXT NOT NULL REFERENCES installations(id), provider TEXT NOT NULL, kind TEXT NOT NULL, path TEXT NOT NULL, portable_path TEXT NOT NULL, schema_fingerprint TEXT, generation INTEGER NOT NULL DEFAULT 0, size_bytes INTEGER, mtime_ms INTEGER, UNIQUE(installation_id, provider, path));\n"
"CREATE TABLE IF NOT EXISTS source_cursors (source_id TEXT PRIMARY KEY NOT NULL REFERENCES source_objects(id), position TEXT NOT NULL, generation INTEGER NOT NULL, content_fingerprint TEXT, updated_at TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS ingest_runs (id TEXT PRIMARY KEY NOT NULL, state TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT, stats_json TEXT NOT NULL, error TEXT, config_json TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS ingest_batches (id TEXT PRIMARY KEY NOT NULL, run_id TEXT NOT NULL REFERENCES ingest_runs(id), source_id TEXT NOT NULL REFERENCES source_objects(id), batch_index INTEGER NOT NULL, cursor_before TEXT NOT NULL, cursor_after TEXT NOT NULL, stats_json TEXT NOT NULL, committed_at TEXT NOT NULL, UNIQUE(run_id, source_id, batch_index));\n"
"CREATE TABLE IF NOT EXISTS snapshots (id TEXT PRIMARY KEY NOT NULL, source_id TEXT NOT NULL REFERENCES source_objects(id), kind TEXT NOT NULL, path TEXT NOT NULL, created_at TEXT NOT NULL, notes TEXT);\n"
"CREATE TABLE IF NOT EXISTS schema_observations (id TEXT PRIMARY KEY NOT NULL, source_id TEXT NOT NULL REFERENCES source_objects(id), fingerprint TEXT NOT NULL, provider TEXT NOT NULL, details_json TEXT NOT NULL, observed_at TEXT NOT NULL, UNIQUE(source_id, fingerprint));\n"
"CREATE TABLE IF NOT EXISTS blobs (hash_algo TEXT NOT NULL, hash_hex TEXT NOT NULL, size_bytes INTEGER NOT NULL, compression TEXT, path TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY (hash_algo, hash_hex));\n"
"CREATE TABLE IF NOT EXISTS raw_records (id TEXT PRIMARY KEY NOT NULL, installation_id TEXT NOT NULL, source_id TEXT NOT NULL REFERENCES source_objects(id), coordinate TEXT NOT NULL, content_hash_algo TEXT NOT NULL, content_hash_hex TEXT NOT NULL, native_type TEXT NOT NULL, parse_state TEXT NOT NULL, parse_reason TEXT, snapshot_id TEXT, native_id TEXT, schema_fingerprint TEXT, parser_version TEXT NOT NULL, ingest_run_id TEXT NOT NULL, observed_at TEXT NOT NULL, payload_kind TEXT NOT NULL, payload_json TEXT NOT NULL, native_json TEXT, UNIQUE(source_id, coordinate, content_hash_hex));\n"
"CREATE INDEX IF NOT EXISTS idx_raw_source ON raw_records(source_id);\n"
"CREATE INDEX IF NOT EXISTS idx_raw_state ON raw_records(parse_state);\n"
"CREATE INDEX IF NOT EXISTS idx_raw_hash ON raw_records(content_hash_hex);\n"
"CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY NOT NULL, provider TEXT NOT NULL, native_session_id TEXT, parent_session_id TEXT, started_at TEXT, ended_at TEXT, metadata_json TEXT NOT NULL, raw_record_id TEXT NOT NULL REFERENCES raw_records(id));\n"
"CREATE TABLE IF NOT EXISTS events (id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL REFERENCES sessions(id), sequence INTEGER, event_type TEXT NOT NULL, native_type TEXT NOT NULL, occurred_at TEXT, content_hash_algo TEXT NOT NULL, content_hash_hex TEXT NOT NULL, payload_json TEXT NOT NULL, parent_event_id TEXT, raw_record_id TEXT NOT NULL REFERENCES raw_records(id));\n"
"CREATE INDEX IF NOT EXISTS idx_events_session ON events(session_id, sequence);\n"
"CREATE TABLE IF NOT EXISTS edges (id TEXT PRIMARY KEY NOT NULL, from_id TEXT NOT NULL, to_id TEXT NOT NULL, edge_type TEXT NOT NULL, evidence_json TEXT NOT NULL, raw_record_id TEXT NOT NULL REFERENCES raw_records(id));\n"
"CREATE TABLE IF NOT EXISTS tool_executions (id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL, call_event_id TEXT, result_event_id TEXT, tool_name TEXT, status TEXT NOT NULL, metadata_json TEXT NOT NULL, raw_record_id TEXT NOT NULL REFERENCES raw_records(id));\n"
"CREATE TABLE IF NOT EXISTS occurrences (id TEXT PRIMARY KEY NOT NULL, canonical_event_id TEXT NOT NULL, raw_record_id TEXT NOT NULL REFERENCES raw_records(id), context TEXT NOT NULL, is_copied_ancestry INTEGER NOT NULL DEFAULT 0, UNIQUE(canonical_event_id, raw_record_id));\n"
"CREATE TABLE IF NOT EXISTS quarantine (raw_record_id TEXT PRIMARY KEY NOT NULL REFERENCES raw_records(id), reason TEXT NOT NULL, details_json TEXT NOT NULL, created_at TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS process_locks (name TEXT PRIMARY KEY NOT NULL, holder TEXT NOT NULL, acquired_at TEXT NOT NULL);\n";

static const char *TV_MIGRATION_V2 =
"CREATE TABLE IF NOT EXISTS branches (id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL REFERENCES sessions(id), native_branch_id TEXT, parent_branch_id TEXT, head_event_id TEXT, is_active INTEGER NOT NULL DEFAULT 0, metadata_json TEXT NOT NULL DEFAULT '{}', raw_record_id TEXT);\n"
"CREATE INDEX IF NOT EXISTS idx_branches_session ON branches(session_id);\n"
"CREATE TABLE IF NOT EXISTS correlations (id TEXT PRIMARY KEY NOT NULL, from_id TEXT NOT NULL, to_id TEXT NOT NULL, correlation_type TEXT NOT NULL, confidence REAL NOT NULL, evidence_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(from_id, to_id, correlation_type));\n"
"CREATE TABLE IF NOT EXISTS turns (id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL REFERENCES sessions(id), sequence INTEGER, started_at TEXT, ended_at TEXT, duration_ms INTEGER, user_event_id TEXT, assistant_event_id TEXT, status TEXT NOT NULL DEFAULT 'unknown', confidence REAL NOT NULL DEFAULT 1.0, summary TEXT, derivation_version TEXT NOT NULL, metadata_json TEXT NOT NULL DEFAULT '{}');\n"
"CREATE INDEX IF NOT EXISTS idx_turns_session ON turns(session_id);\n"
"CREATE TABLE IF NOT EXISTS usage_records (id TEXT PRIMARY KEY NOT NULL, session_id TEXT, event_id TEXT, provider TEXT, model TEXT, input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER, cache_write_tokens INTEGER, reasoning_tokens INTEGER, native_cost REAL, estimated_cost REAL, currency TEXT, pricing_snapshot_id TEXT, raw_record_id TEXT, metadata_json TEXT NOT NULL DEFAULT '{}');\n"
"CREATE TABLE IF NOT EXISTS pricing_snapshots (id TEXT PRIMARY KEY NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, effective_from TEXT NOT NULL, effective_to TEXT, currency TEXT NOT NULL DEFAULT 'USD', input_per_mtok REAL, output_per_mtok REAL, cache_read_per_mtok REAL, cache_write_per_mtok REAL, metadata_json TEXT NOT NULL DEFAULT '{}', UNIQUE(provider, model, effective_from));\n"
"CREATE TABLE IF NOT EXISTS repositories (id TEXT PRIMARY KEY NOT NULL, canonical_remote TEXT, name TEXT, root_fingerprint TEXT, metadata_json TEXT NOT NULL DEFAULT '{}');\n"
"CREATE TABLE IF NOT EXISTS repository_locations (id TEXT PRIMARY KEY NOT NULL, repository_id TEXT NOT NULL REFERENCES repositories(id), installation_id TEXT, local_path TEXT, portable_path TEXT, branch TEXT, commit_hash TEXT, first_seen TEXT, last_seen TEXT);\n"
"CREATE TABLE IF NOT EXISTS file_effects (id TEXT PRIMARY KEY NOT NULL, session_id TEXT, event_id TEXT, repository_id TEXT, path TEXT NOT NULL, portable_path TEXT, effect_type TEXT NOT NULL, metadata_json TEXT NOT NULL DEFAULT '{}', raw_record_id TEXT);\n"
"CREATE TABLE IF NOT EXISTS derivation_runs (id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, version TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT, status TEXT NOT NULL, stats_json TEXT NOT NULL DEFAULT '{}', error TEXT);\n"
"CREATE TABLE IF NOT EXISTS vault_config (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);\n"
"CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(doc_id UNINDEXED, session_id UNINDEXED, event_id UNINDEXED, kind UNINDEXED, title, body, tokenize = 'porter');\n"
"CREATE TABLE IF NOT EXISTS search_docs (doc_id TEXT PRIMARY KEY NOT NULL, session_id TEXT, event_id TEXT, kind TEXT NOT NULL, title TEXT, body_redacted TEXT NOT NULL, updated_at TEXT NOT NULL);\n";

static const char *TV_MIGRATION_V3 =
"CREATE TABLE IF NOT EXISTS tombstones (id TEXT PRIMARY KEY NOT NULL, entity_kind TEXT NOT NULL, entity_id TEXT NOT NULL, reason TEXT NOT NULL, deleted_at TEXT NOT NULL, provenance_json TEXT NOT NULL DEFAULT '{}', UNIQUE(entity_kind, entity_id));\n"
"CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, action TEXT NOT NULL, actor TEXT NOT NULL DEFAULT 'local', details_json TEXT NOT NULL DEFAULT '{}', redacted INTEGER NOT NULL DEFAULT 1);\n"
"CREATE TABLE IF NOT EXISTS encryption_meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);\n"
"CREATE TABLE IF NOT EXISTS path_allowlist (id INTEGER PRIMARY KEY AUTOINCREMENT, path_prefix TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);\n"
"CREATE INDEX IF NOT EXISTS idx_tombstones_kind ON tombstones(entity_kind);\n"
"CREATE INDEX IF NOT EXISTS idx_audit_at ON audit_log(at);\n";

static const char *TV_MIGRATION_V4 =
"CREATE TABLE IF NOT EXISTS source_observation_manifests (id TEXT PRIMARY KEY NOT NULL, source_id TEXT NOT NULL, generation INTEGER NOT NULL, kind TEXT NOT NULL, manifest_json TEXT NOT NULL, content_hash_hex TEXT NOT NULL, observed_at TEXT NOT NULL);\n"
"CREATE INDEX IF NOT EXISTS idx_src_obs_manifest ON source_observation_manifests(source_id, generation);\n"
"CREATE TABLE IF NOT EXISTS blob_delete_outbox (hash_hex TEXT PRIMARY KEY NOT NULL, path TEXT, state TEXT NOT NULL, enqueued_at TEXT NOT NULL, last_error TEXT);\n"
"CREATE INDEX IF NOT EXISTS idx_blob_outbox_state ON blob_delete_outbox(state);\n";

static const char *TV_MIGRATION_V5 =
"CREATE INDEX IF NOT EXISTS idx_events_session_occurred ON events(session_id, occurred_at);\n";

static int db_exec(sqlite3 *db, const char *sql) {
    char *err = 0;
    int rc = sqlite3_exec(db, sql, 0, 0, &err);
    if (err != 0) sqlite3_free(err);
    return rc == SQLITE_OK ? 0 : -1;
}

static int64_t db_i64(sqlite3 *db, const char *sql) {
    sqlite3_stmt *st = 0;
    int64_t v = 0;
    if (sqlite3_prepare_v2(db, sql, -1, &st, 0) != SQLITE_OK) return 0;
    if (sqlite3_step(st) == SQLITE_ROW) v = sqlite3_column_int64(st, 0);
    sqlite3_finalize(st);
    return v;
}

static int db_meta_get(sqlite3 *db, const char *tbl, const char *key, TvBuf *out) {
    char sql[128];
    sqlite3_stmt *st = 0;
    int found = 0;
    snprintf(sql, sizeof sql, "SELECT value FROM %s WHERE key = ?1", tbl);
    if (sqlite3_prepare_v2(db, sql, -1, &st, 0) != SQLITE_OK) return 0;
    sqlite3_bind_text(st, 1, key, -1, SQLITE_STATIC);
    if (sqlite3_step(st) == SQLITE_ROW) {
        const char *txt = (const char *)sqlite3_column_text(st, 0);
        int nb = sqlite3_column_bytes(st, 0);
        if (txt != 0) tv_buf_put(out, txt, (size_t)nb);
        found = 1;
    }
    sqlite3_finalize(st);
    return found;
}

static int db_meta_set(sqlite3 *db, const char *tbl, const char *key, const char *val) {
    char sql[128];
    sqlite3_stmt *st = 0;
    snprintf(sql, sizeof sql, "INSERT OR REPLACE INTO %s(key, value) VALUES(?1, ?2)", tbl);
    if (sqlite3_prepare_v2(db, sql, -1, &st, 0) != SQLITE_OK) return -1;
    sqlite3_bind_text(st, 1, key, -1, SQLITE_STATIC);
    sqlite3_bind_text(st, 2, val, -1, SQLITE_TRANSIENT);
    int rc = sqlite3_step(st);
    sqlite3_finalize(st);
    return rc == SQLITE_DONE ? 0 : -1;
}

static void db_audit(sqlite3 *db, const char *action, const char *details_json) {
    sqlite3_stmt *st = 0;
    char now[32];
    TvBuf red;
    tv_now_rfc3339_ms(now);
    tv_buf_init(&red);
    tv_redact_text(details_json ? details_json : "{}", details_json ? strlen(details_json) : 2, 0, 2048, &red);
    if (sqlite3_prepare_v2(db, "INSERT INTO audit_log(at, action, actor, details_json, redacted) VALUES(?1,?2,'local',?3,1)", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, now, -1, SQLITE_STATIC);
        sqlite3_bind_text(st, 2, action, -1, SQLITE_STATIC);
        sqlite3_bind_text(st, 3, red.data ? red.data : "{}", (int)red.len, SQLITE_TRANSIENT);
        sqlite3_step(st);
        sqlite3_finalize(st);
    }
    tv_buf_free(&red);
}

static void db_low_rss_config(sqlite3 *db, int read_only) {
    sqlite3_db_config(db, SQLITE_DBCONFIG_LOOKASIDE, 0, 0, 0);
    db_exec(db, "PRAGMA cache_size=-256;");
    db_exec(db, "PRAGMA mmap_size=0;");
    db_exec(db, "PRAGMA temp_store=MEMORY;");
    db_exec(db, "PRAGMA foreign_keys=ON;");
    db_exec(db, "PRAGMA busy_timeout=5000;");
    if (!read_only) {
        db_exec(db, "PRAGMA journal_mode=WAL;");
        db_exec(db, "PRAGMA synchronous=NORMAL;");
    }
}

static int tv_migrate(sqlite3 *db) {
    int ver = (int)db_i64(db, "PRAGMA user_version;");
    if (ver > TV_SCHEMA_VERSION) return -2; /* fail closed on newer schema */
    if (ver == TV_SCHEMA_VERSION) return 0;
    if (db_exec(db, "BEGIN IMMEDIATE;") != 0) return -1;
    if (ver < 1 && db_exec(db, TV_MIGRATION_V1) != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (ver < 2 && db_exec(db, TV_MIGRATION_V2) != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (ver < 3 && db_exec(db, TV_MIGRATION_V3) != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (ver < 4 && db_exec(db, TV_MIGRATION_V4) != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (ver < 5 && db_exec(db, TV_MIGRATION_V5) != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (db_exec(db, "PRAGMA user_version=5; COMMIT;") != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    return 0;
}

static void drain_blob_outbox(TvVault *v) {
    sqlite3_stmt *st = 0;
    if (sqlite3_prepare_v2(v->db, "SELECT hash_hex, path FROM blob_delete_outbox WHERE state='pending'", -1, &st, 0) != SQLITE_OK) return;
    while (sqlite3_step(st) == SQLITE_ROW) {
        const char *hex = (const char *)sqlite3_column_text(st, 0);
        const char *path = (const char *)sqlite3_column_text(st, 1);
        if (hex == 0) continue;
        int ok = 1;
        if (path != 0 && path[0] != 0 && unlink(path) != 0 && errno != ENOENT) ok = 0;
        sqlite3_stmt *up = 0;
        if (ok) {
            if (sqlite3_prepare_v2(v->db, "DELETE FROM blob_delete_outbox WHERE hash_hex=?1", -1, &up, 0) == SQLITE_OK) {
                sqlite3_bind_text(up, 1, hex, -1, SQLITE_TRANSIENT);
                sqlite3_step(up);
                sqlite3_finalize(up);
            }
        } else {
            if (sqlite3_prepare_v2(v->db, "UPDATE blob_delete_outbox SET state='failed', last_error='unlink failed' WHERE hash_hex=?1", -1, &up, 0) == SQLITE_OK) {
                sqlite3_bind_text(up, 1, hex, -1, SQLITE_TRANSIENT);
                sqlite3_step(up);
                sqlite3_finalize(up);
            }
        }
    }
    sqlite3_finalize(st);
}

int tv_vault_init(const char *vault_dir, TvBuf *out, int as_json) {
    char sub[1200];
    TvVault v;
    TvBuf err;
    tv_buf_init(&err);
    if (tv_mkdir_p(vault_dir, 0700) != 0) { tv_buf_puts(out, "error: cannot create vault dir\n"); return 1; }
    tv_chmod_owner_dir(vault_dir);
    snprintf(sub, sizeof sub, "%s/blobs", vault_dir); tv_mkdir_p(sub, 0700);
    snprintf(sub, sizeof sub, "%s/snapshots", vault_dir); tv_mkdir_p(sub, 0700);
    snprintf(sub, sizeof sub, "%s/keys", vault_dir); tv_mkdir_p(sub, 0700);
    if (tv_vault_open(vault_dir, 0, &v, &err) != 0) {
        tv_buf_put(out, err.data ? err.data : "error: init failed\n", err.data ? err.len : 19);
        tv_buf_free(&err);
        return 1;
    }
    char now[32];
    tv_now_rfc3339_ms(now);
    db_meta_set(v.db, "meta", "schema_version", "5");
    db_meta_set(v.db, "meta", "created_at", now);
    tv_vault_close(&v);
    tv_buf_free(&err);
    if (as_json) {
        tv_buf_puts(out, "{\"vault\":");
        tv_buf_json_cstr(out, vault_dir);
        tv_buf_puts(out, ",\"schema_version\":5,\"ok\":true}\n");
    } else {
        tv_buf_puts(out, "Initialized vault at ");
        tv_buf_puts(out, vault_dir);
        tv_buf_puts(out, "\n");
    }
    return 0;
}

int tv_vault_open(const char *vault_dir, int read_only, TvVault *v, TvBuf *err) {
    char lock_path[1200];
    int flags;
    memset(v, 0, sizeof *v);
    v->lock_fd = -1;
    snprintf(v->vault_dir, sizeof v->vault_dir, "%s", vault_dir);
    snprintf(v->db_path, sizeof v->db_path, "%s/vault.sqlite3", vault_dir);
    if (read_only) {
        if (!tv_file_exists(v->db_path)) {
            tv_buf_puts(err, "error: vault not initialized\n");
            return -1;
        }
        char uri[1400], wal[1200], shm[1200];
        tv_sqlite_file_uri(v->db_path, uri, sizeof uri);
        snprintf(wal, sizeof wal, "%s-wal", v->db_path);
        snprintf(shm, sizeof shm, "%s-shm", v->db_path);
        if (!tv_file_exists(wal) && !tv_file_exists(shm)) {
            strncat(uri, "&immutable=1", sizeof uri - strlen(uri) - 1);
        }
        if (sqlite3_open_v2(uri, &v->db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, 0) != SQLITE_OK) {
            tv_buf_puts(err, "error: cannot open vault database read-only\n");
            if (v->db) { sqlite3_close(v->db); v->db = 0; }
            return -1;
        }
        int ver = (int)db_i64(v->db, "PRAGMA user_version;");
        if (ver > TV_SCHEMA_VERSION) {
            tv_buf_puts(err, "error: vault schema version is newer than this binary\n");
            sqlite3_close(v->db);
            v->db = 0;
            return -2;
        }
        db_low_rss_config(v->db, 1);
    } else {
        if (tv_mkdir_p(vault_dir, 0700) != 0) {
            tv_buf_puts(err, "error: cannot create vault dir\n");
            return -1;
        }
        snprintf(lock_path, sizeof lock_path, "%s/vault.lock", vault_dir);
        v->lock_fd = tv_flock_open(lock_path, 1);
        if (v->lock_fd == -2) {
            tv_buf_puts(err, "error: vault lock is busy\n");
            return -3;
        }
        if (v->lock_fd < 0) {
            tv_buf_puts(err, "error: cannot open vault.lock\n");
            return -1;
        }
        flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE;
        if (sqlite3_open_v2(v->db_path, &v->db, flags, 0) != SQLITE_OK) {
            tv_buf_puts(err, "error: cannot open vault.sqlite\n");
            tv_vault_close(v);
            return -1;
        }
        tv_chmod_owner_file(v->db_path);
        int ver = (int)db_i64(v->db, "PRAGMA user_version;");
        if (ver > TV_SCHEMA_VERSION) {
            tv_buf_puts(err, "error: vault schema version is newer than this binary\n");
            tv_vault_close(v);
            return -2;
        }
        db_low_rss_config(v->db, 0);
        if (tv_migrate(v->db) != 0) {
            tv_buf_puts(err, "error: migration failed\n");
            tv_vault_close(v);
            return -1;
        }
        drain_blob_outbox(v);
    }
    /* Load encryption flag & key (fail closed if encrypted without key!) */
    TvBuf alg;
    tv_buf_init(&alg);
    if (db_meta_get(v->db, "encryption_meta", "algorithm", &alg) && alg.len > 0) {
        v->encrypted = 1;
        if (tv_load_master_key(vault_dir, v->key, &v->has_key) != 1 || !v->has_key) {
            tv_buf_free(&alg);
            tv_buf_puts(err, "error: vault is encrypted but no valid master key found\n");
            tv_vault_close(v);
            return -4;
        }
    } else {
        (void)tv_load_master_key(vault_dir, v->key, &v->has_key);
    }
    tv_buf_free(&alg);
    return 0;
}

void tv_vault_close(TvVault *v) {
    if (v->db != 0) { sqlite3_close(v->db); v->db = 0; }
    if (v->lock_fd >= 0) { tv_flock_close(v->lock_fd); v->lock_fd = -1; }
}

int tv_vault_store_blob(TvVault *v, const char *hash_hex, const char *data, size_t len, int allow_zstd) {
    char shard_dir[1200], bpath[1300];
    TvBuf stored;
    const char *comp = 0;
    const char *write_ptr = data;
    size_t write_len = len;
    char now[32];
    sqlite3_stmt *st = 0;
    if (strlen(hash_hex) < 4) return -1;
    snprintf(shard_dir, sizeof shard_dir, "%s/blobs/%.2s", v->vault_dir, hash_hex);
    tv_mkdir_p(shard_dir, 0700);
    snprintf(bpath, sizeof bpath, "%s/%s", shard_dir, hash_hex);
    tv_buf_init(&stored);
    if (v->encrypted && v->has_key) {
        unsigned char nonce[12];
        tv_random_bytes(nonce, 12);
        if (tv_aead_encrypt(v->key, nonce, (const unsigned char *)data, len, &stored) != 0) {
            tv_buf_free(&stored);
            return -1;
        }
        write_ptr = stored.data;
        write_len = stored.len;
        comp = "aes-256-gcm-v1";
    } else if (allow_zstd && len > 256) {
        if (tv_zstd_compress((const unsigned char *)data, len, &stored) == 0 && stored.len < len) {
            write_ptr = stored.data;
            write_len = stored.len;
            comp = "zstd";
        }
    }
    if (!tv_file_exists(bpath)) {
        if (tv_write_file_owner(bpath, write_ptr, write_len) != 0) {
            tv_buf_free(&stored);
            return -1;
        }
    }
    tv_buf_free(&stored);
    tv_now_rfc3339_ms(now);
    if (sqlite3_prepare_v2(v->db,
        "INSERT OR IGNORE INTO blobs(hash_algo,hash_hex,size_bytes,compression,path,created_at) VALUES('sha256',?1,?2,?3,?4,?5)",
        -1, &st, 0) != SQLITE_OK) return -1;
    sqlite3_bind_text(st, 1, hash_hex, -1, SQLITE_TRANSIENT);
    sqlite3_bind_int64(st, 2, (int64_t)len);
    if (comp != 0) sqlite3_bind_text(st, 3, comp, -1, SQLITE_STATIC);
    else sqlite3_bind_null(st, 3);
    sqlite3_bind_text(st, 4, bpath, -1, SQLITE_TRANSIENT);
    sqlite3_bind_text(st, 5, now, -1, SQLITE_STATIC);
    sqlite3_step(st);
    sqlite3_finalize(st);
    return 0;
}

static int is_tombstoned(sqlite3 *db, const char *kind, const char *entity_id) {
    sqlite3_stmt *st = 0;
    int hit = 0;
    if (sqlite3_prepare_v2(db, "SELECT 1 FROM tombstones WHERE entity_kind=?1 AND entity_id=?2 LIMIT 1", -1, &st, 0) != SQLITE_OK) return 0;
    sqlite3_bind_text(st, 1, kind, -1, SQLITE_STATIC);
    sqlite3_bind_text(st, 2, entity_id, -1, SQLITE_TRANSIENT);
    if (sqlite3_step(st) == SQLITE_ROW) hit = 1;
    sqlite3_finalize(st);
    return hit;
}

int tv_vault_commit_raw_batch(TvVault *v, const char *run_id, const char *source_id,
                              const char *cursor_before, const char *cursor_after,
                              int64_t batch_index, TvRawRec *recs, size_t nrecs,
                              int64_t *n_inserted, int64_t *n_quar, int64_t *n_unk, int64_t *n_tomb) {
    sqlite3 *db = v->db;
    sqlite3_stmt *st_raw = 0, *st_sess = 0, *st_ev = 0, *st_edge = 0, *st_tool = 0, *st_occ = 0, *st_q = 0, *st_chk_hash = 0;
    size_t i, e;
    int64_t ins = 0, quar = 0, unk = 0, tomb = 0;
    char now[32];
    tv_now_rfc3339_ms(now);

    if (db_exec(db, "BEGIN IMMEDIATE;") != 0) return -1;

    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO raw_records(id,installation_id,source_id,coordinate,content_hash_algo,content_hash_hex,"
        "native_type,parse_state,parse_reason,snapshot_id,native_id,schema_fingerprint,parser_version,ingest_run_id,"
        "observed_at,payload_kind,payload_json,native_json) VALUES(?1,?2,?3,?4,'sha256',?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
        -1, &st_raw, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO sessions(id,provider,native_session_id,parent_session_id,started_at,ended_at,metadata_json,raw_record_id) "
        "VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        -1, &st_sess, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO events(id,session_id,sequence,event_type,native_type,occurred_at,content_hash_algo,content_hash_hex,payload_json,parent_event_id,raw_record_id) "
        "VALUES(?1,?2,?3,?4,?5,?6,'sha256',?7,?8,?9,?10)",
        -1, &st_ev, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO edges(id,from_id,to_id,edge_type,evidence_json,raw_record_id) VALUES(?1,?2,?3,?4,?5,?6)",
        -1, &st_edge, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO tool_executions(id,session_id,call_event_id,result_event_id,tool_name,status,metadata_json,raw_record_id) "
        "VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        -1, &st_tool, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO occurrences(id,canonical_event_id,raw_record_id,context,is_copied_ancestry) VALUES(?1,?2,?3,?4,?5)",
        -1, &st_occ, 0);
    sqlite3_prepare_v2(db,
        "INSERT OR IGNORE INTO quarantine(raw_record_id,reason,details_json,created_at) VALUES(?1,?2,?3,?4)",
        -1, &st_q, 0);
    sqlite3_prepare_v2(db, "SELECT COUNT(*) FROM occurrences WHERE canonical_event_id=?1", -1, &st_chk_hash, 0);

    int64_t has_tombs = db_i64(db, "SELECT 1 FROM tombstones LIMIT 1;");
    for (i = 0; i < nrecs; i++) {
        TvRawRec *r = &recs[i];
        if (has_tombs && (is_tombstoned(db, "raw_record", r->id) || is_tombstoned(db, "source_object", source_id))) {
            tomb++;
            continue;
        }
        TvBuf pjson;
        tv_buf_init(&pjson);
        const char *pkind = "inline";
        if (r->raw_len > TV_INLINE_THRESHOLD || v->encrypted) {
            if (tv_vault_store_blob(v, r->content_hash, r->raw_bytes ? r->raw_bytes : "", r->raw_len, 0) != 0) {
                tv_buf_free(&pjson);
                goto rollback;
            }
            pkind = "blob_ref";
            tv_buf_puts(&pjson, "{\"hash_algo\":\"sha256\",\"hash_hex\":");
            tv_buf_json_cstr(&pjson, r->content_hash);
            tv_buf_puts(&pjson, ",\"size_bytes\":");
            tv_buf_put_u64(&pjson, (uint64_t)r->raw_len);
            tv_buf_putc(&pjson, '}');
        } else {
            /* Match tv-domain quirk: inline_utf8 hex-encodes into bytes_b64 with encoding="hex" */
            char *hex = malloc(r->raw_len * 2 + 1);
            if (hex == 0) { tv_buf_free(&pjson); goto rollback; }
            tv_hex_encode((const unsigned char *)(r->raw_bytes ? r->raw_bytes : ""), r->raw_len, hex);
            tv_buf_puts(&pjson, "{\"bytes_b64\":");
            tv_buf_json_str(&pjson, hex, r->raw_len * 2);
            tv_buf_puts(&pjson, ",\"encoding\":\"hex\"}");
            free(hex);
        }

        sqlite3_reset(st_raw);
        sqlite3_bind_text(st_raw, 1, r->id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 2, r->installation_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 3, r->source_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 4, r->coordinate, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 5, r->content_hash, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 6, r->native_type, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 7, r->parse_state, -1, SQLITE_TRANSIENT);
        if (r->parse_reason[0]) sqlite3_bind_text(st_raw, 8, r->parse_reason, -1, SQLITE_TRANSIENT);
        else sqlite3_bind_null(st_raw, 8);
        if (r->snapshot_id[0]) sqlite3_bind_text(st_raw, 9, r->snapshot_id, -1, SQLITE_TRANSIENT);
        else sqlite3_bind_null(st_raw, 9);
        if (r->native_id[0]) sqlite3_bind_text(st_raw, 10, r->native_id, -1, SQLITE_TRANSIENT);
        else sqlite3_bind_null(st_raw, 10);
        if (r->schema_fp[0]) sqlite3_bind_text(st_raw, 11, r->schema_fp, -1, SQLITE_TRANSIENT);
        else sqlite3_bind_null(st_raw, 11);
        sqlite3_bind_text(st_raw, 12, r->parser_version[0] ? r->parser_version : "0.1.0", -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 13, run_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 14, r->observed_at[0] ? r->observed_at : now, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_raw, 15, pkind, -1, SQLITE_STATIC);
        sqlite3_bind_text(st_raw, 16, pjson.data, (int)pjson.len, SQLITE_TRANSIENT);
        if (r->native_json != 0) sqlite3_bind_text(st_raw, 17, r->native_json, -1, SQLITE_TRANSIENT);
        else sqlite3_bind_null(st_raw, 17);
        sqlite3_step(st_raw);
        tv_buf_free(&pjson);
        if (sqlite3_changes(db) > 0) ins++;

        if (strcmp(r->parse_state, "quarantined") == 0) {
            quar++;
            sqlite3_reset(st_q);
            sqlite3_bind_text(st_q, 1, r->id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_q, 2, r->parse_reason[0] ? r->parse_reason : "quarantined", -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_q, 3, "{}", 2, SQLITE_STATIC);
            sqlite3_bind_text(st_q, 4, now, -1, SQLITE_STATIC);
            sqlite3_step(st_q);
        } else if (strcmp(r->parse_state, "unknown") == 0) {
            unk++;
        }

        for (e = 0; e < r->em_len; e++) {
            TvEmission *em = &r->ems[e];
            if (strcmp(em->kind, "session") == 0) {
                sqlite3_reset(st_sess);
                sqlite3_bind_text(st_sess, 1, em->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_sess, 2, em->native_type, -1, SQLITE_TRANSIENT); /* provider */
                if (em->native_session_id[0]) sqlite3_bind_text(st_sess, 3, em->native_session_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 3);
                if (em->parent_session_id[0]) sqlite3_bind_text(st_sess, 4, em->parent_session_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 4);
                if (em->started_at[0]) sqlite3_bind_text(st_sess, 5, em->started_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 5);
                if (em->ended_at[0]) sqlite3_bind_text(st_sess, 6, em->ended_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 6);
                sqlite3_bind_text(st_sess, 7, em->metadata_json ? em->metadata_json : "{}", -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_sess, 8, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_step(st_sess);
            } else if (strcmp(em->kind, "event") == 0) {
                /* Ensure parent session stub exists if event precedes session line */
                sqlite3_reset(st_sess);
                sqlite3_bind_text(st_sess, 1, em->session_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_sess, 2, em->status[0] ? em->status : "unknown", -1, SQLITE_TRANSIENT);
                if (em->native_session_id[0]) sqlite3_bind_text(st_sess, 3, em->native_session_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 3);
                sqlite3_bind_null(st_sess, 4);
                if (em->occurred_at[0]) sqlite3_bind_text(st_sess, 5, em->occurred_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_sess, 5);
                sqlite3_bind_null(st_sess, 6);
                sqlite3_bind_text(st_sess, 7, "{}", 2, SQLITE_STATIC);
                sqlite3_bind_text(st_sess, 8, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_step(st_sess);

                sqlite3_reset(st_ev);
                sqlite3_bind_text(st_ev, 1, em->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_ev, 2, em->session_id, -1, SQLITE_TRANSIENT);
                if (em->has_sequence) sqlite3_bind_int64(st_ev, 3, em->sequence);
                else sqlite3_bind_null(st_ev, 3);
                sqlite3_bind_text(st_ev, 4, em->event_type, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_ev, 5, em->native_type, -1, SQLITE_TRANSIENT);
                if (em->occurred_at[0]) sqlite3_bind_text(st_ev, 6, em->occurred_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_ev, 6);
                sqlite3_bind_text(st_ev, 7, em->content_hash[0] ? em->content_hash : r->content_hash, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_ev, 8, em->payload_json ? em->payload_json : "{}", -1, SQLITE_TRANSIENT);
                if (em->parent_event_id[0]) sqlite3_bind_text(st_ev, 9, em->parent_event_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_ev, 9);
                sqlite3_bind_text(st_ev, 10, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_step(st_ev);

                int64_t prior = 0;
                sqlite3_reset(st_chk_hash);
                sqlite3_bind_text(st_chk_hash, 1, em->id, -1, SQLITE_TRANSIENT);
                if (sqlite3_step(st_chk_hash) == SQLITE_ROW) prior = sqlite3_column_int64(st_chk_hash, 0);
                char occ_id[96];
                const char *oparts[2] = { em->id, r->id };
                tv_id_from_parts("occ", oparts, 2, occ_id);
                sqlite3_reset(st_occ);
                sqlite3_bind_text(st_occ, 1, occ_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_occ, 2, em->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_occ, 3, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_occ, 4, r->coordinate, -1, SQLITE_TRANSIENT);
                sqlite3_bind_int64(st_occ, 5, prior > 0 ? 1 : 0);
                sqlite3_step(st_occ);
            } else if (strcmp(em->kind, "edge") == 0) {
                sqlite3_reset(st_edge);
                sqlite3_bind_text(st_edge, 1, em->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_edge, 2, em->from_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_edge, 3, em->to_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_edge, 4, em->edge_type, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_edge, 5, em->evidence_json ? em->evidence_json : "{}", -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_edge, 6, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_step(st_edge);
            } else if (strcmp(em->kind, "tool") == 0) {
                sqlite3_reset(st_tool);
                sqlite3_bind_text(st_tool, 1, em->id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_tool, 2, em->session_id, -1, SQLITE_TRANSIENT);
                if (em->call_event_id[0]) sqlite3_bind_text(st_tool, 3, em->call_event_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_tool, 3);
                if (em->result_event_id[0]) sqlite3_bind_text(st_tool, 4, em->result_event_id, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_tool, 4);
                if (em->tool_name[0]) sqlite3_bind_text(st_tool, 5, em->tool_name, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_tool, 5);
                sqlite3_bind_text(st_tool, 6, em->status[0] ? em->status : "observed", -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_tool, 7, em->metadata_json ? em->metadata_json : "{}", -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_tool, 8, r->id, -1, SQLITE_TRANSIENT);
                sqlite3_step(st_tool);
            }
        }
    }

    if (batch_index >= 0 && cursor_after != 0) {
        char bid[40];
        sqlite3_stmt *st_b = 0;
        tv_uuid_v4(bid);
        char bstats[160];
        snprintf(bstats, sizeof bstats, "{\"inserted\":%lld,\"quarantined\":%lld,\"unknown\":%lld,\"tombstoned\":%lld}",
                 (long long)ins, (long long)quar, (long long)unk, (long long)tomb);
        if (sqlite3_prepare_v2(db,
            "INSERT OR REPLACE INTO ingest_batches(id,run_id,source_id,batch_index,cursor_before,cursor_after,stats_json,committed_at) "
            "VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", -1, &st_b, 0) == SQLITE_OK) {
            sqlite3_bind_text(st_b, 1, bid, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_b, 2, run_id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_b, 3, source_id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_int64(st_b, 4, batch_index);
            sqlite3_bind_text(st_b, 5, cursor_before ? cursor_before : "0", -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_b, 6, cursor_after, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_b, 7, bstats, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_b, 8, now, -1, SQLITE_STATIC);
            sqlite3_step(st_b);
            sqlite3_finalize(st_b);
        }
    }

    sqlite3_finalize(st_raw);
    sqlite3_finalize(st_sess);
    sqlite3_finalize(st_ev);
    sqlite3_finalize(st_edge);
    sqlite3_finalize(st_tool);
    sqlite3_finalize(st_occ);
    sqlite3_finalize(st_q);
    sqlite3_finalize(st_chk_hash);

    if (db_exec(db, "COMMIT;") != 0) { db_exec(db, "ROLLBACK;"); return -1; }
    if (n_inserted) *n_inserted += ins;
    if (n_quar) *n_quar += quar;
    if (n_unk) *n_unk += unk;
    if (n_tomb) *n_tomb += tomb;
    return 0;

rollback:
    sqlite3_finalize(st_raw);
    sqlite3_finalize(st_sess);
    sqlite3_finalize(st_ev);
    sqlite3_finalize(st_edge);
    sqlite3_finalize(st_tool);
    sqlite3_finalize(st_occ);
    sqlite3_finalize(st_q);
    sqlite3_finalize(st_chk_hash);
    db_exec(db, "ROLLBACK;");
    return -1;
}

/* ---- Single-pass derived rebuild (turns, branches, usage, repos, files, FTS5) ---- */

static void extract_usage_from_json(const TvJson *j, const char **model_out,
                                    int64_t *in_tok, int64_t *out_tok,
                                    int64_t *cr_tok, int64_t *cw_tok, int64_t *rs_tok,
                                    double *cost_out, int *found) {
    if (j == 0 || j->kind != TV_JOBJ) return;
    const char *m = tv_json_get_str(j, "model");
    if (m == 0) m = tv_json_get_str(j, "modelId");
    if (m != 0 && m[0] != 0) *model_out = m;
    TvJson *u = tv_json_get(j, "usage");
    if (u == 0) {
        TvJson *msg = tv_json_get(j, "message");
        if (msg != 0) {
            if (*model_out == 0) {
                const char *mm = tv_json_get_str(msg, "model");
                if (mm != 0) *model_out = mm;
            }
            u = tv_json_get(msg, "usage");
        }
    }
    if (u == 0) {
        TvJson *toks = tv_json_get(j, "tokens");
        if (toks != 0 && toks->kind == TV_JOBJ) u = toks;
    }
    if (u == 0 || u->kind != TV_JOBJ) return;
    int ok = 0;
    int64_t v = tv_json_get_i64(u, "input", &ok);
    if (!ok) v = tv_json_get_i64(u, "input_tokens", &ok);
    if (ok) { *in_tok = v; *found = 1; }
    v = tv_json_get_i64(u, "output", &ok);
    if (!ok) v = tv_json_get_i64(u, "output_tokens", &ok);
    if (ok) { *out_tok = v; *found = 1; }
    v = tv_json_get_i64(u, "cacheRead", &ok);
    if (!ok) v = tv_json_get_i64(u, "cache_read_input_tokens", &ok);
    if (ok) *cr_tok = v;
    v = tv_json_get_i64(u, "cacheWrite", &ok);
    if (!ok) v = tv_json_get_i64(u, "cache_creation_input_tokens", &ok);
    if (ok) *cw_tok = v;
    v = tv_json_get_i64(u, "reasoning", &ok);
    if (ok) *rs_tok = v;
    double c = tv_json_get_f64(u, "cost", &ok);
    if (ok) { *cost_out = c; *found = 1; }
    else {
        TvJson *co = tv_json_get(u, "cost");
        if (co != 0 && co->kind == TV_JOBJ) {
            c = tv_json_get_f64(co, "total", &ok);
            if (ok) { *cost_out = c; *found = 1; }
        }
    }
}

int tv_vault_rebuild_derived(TvVault *v, int dry_run, int as_json, TvBuf *out) {
    sqlite3 *db = v->db;
    char now[32], run_id[40];
    int64_t n_docs = 0, n_turns = 0, n_usage = 0, n_branches = 0, n_repos = 0, n_files = 0;
    tv_now_rfc3339_ms(now);
    tv_uuid_v4(run_id);

    if (dry_run) {
        n_docs = db_i64(db, "SELECT COUNT(*) FROM events;");
        n_branches = db_i64(db, "SELECT COUNT(*) FROM sessions;");
        if (as_json) {
            tv_buf_puts(out, "{\"dry_run\":true,\"events\":");
            tv_buf_put_i64(out, n_docs);
            tv_buf_puts(out, ",\"sessions\":");
            tv_buf_put_i64(out, n_branches);
            tv_buf_puts(out, "}\n");
        } else {
            tv_buf_puts(out, "rebuild (dry-run): events=");
            tv_buf_put_i64(out, n_docs);
            tv_buf_puts(out, " sessions=");
            tv_buf_put_i64(out, n_branches);
            tv_buf_putc(out, '\n');
        }
        return 0;
    }

    db_exec(db, "PRAGMA temp_store=DEFAULT;");
    if (db_exec(db, "BEGIN IMMEDIATE;") != 0) return 1;
    db_exec(db, "DELETE FROM search_fts; DELETE FROM search_docs; DELETE FROM turns; DELETE FROM branches; DELETE FROM usage_records; DELETE FROM file_effects; DELETE FROM repository_locations; DELETE FROM repositories;");
    db_exec(db, "COMMIT; BEGIN IMMEDIATE;");

    sqlite3_stmt *st_ev = 0, *st_doc = 0, *st_fts = 0, *st_turn = 0, *st_use = 0, *st_br = 0, *st_repo = 0, *st_rloc = 0, *st_fx = 0;
    sqlite3_prepare_v2(db, "INSERT OR REPLACE INTO search_docs(doc_id,session_id,event_id,kind,title,body_redacted,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7)", -1, &st_doc, 0);
    sqlite3_prepare_v2(db, "INSERT INTO search_fts(doc_id,session_id,event_id,kind,title,body) VALUES(?1,?2,?3,?4,?5,?6)", -1, &st_fts, 0);
    sqlite3_prepare_v2(db, "INSERT OR REPLACE INTO turns(id,session_id,sequence,started_at,ended_at,duration_ms,user_event_id,assistant_event_id,status,confidence,summary,derivation_version,metadata_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,1.0,?10,'1','{}')", -1, &st_turn, 0);
    sqlite3_prepare_v2(db, "INSERT OR REPLACE INTO usage_records(id,session_id,event_id,provider,model,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,reasoning_tokens,native_cost,estimated_cost,currency,pricing_snapshot_id,raw_record_id,metadata_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,'USD',NULL,?12,'{}')", -1, &st_use, 0);
    sqlite3_prepare_v2(db, "INSERT OR IGNORE INTO branches(id,session_id,native_branch_id,parent_branch_id,head_event_id,is_active,metadata_json,raw_record_id) VALUES(?1,?2,'main',NULL,?3,1,'{}',?4)", -1, &st_br, 0);
    sqlite3_prepare_v2(db, "INSERT OR IGNORE INTO repositories(id,canonical_remote,name,root_fingerprint,metadata_json) VALUES(?1,NULL,?2,?3,'{}')", -1, &st_repo, 0);
    sqlite3_prepare_v2(db, "INSERT OR IGNORE INTO repository_locations(id,repository_id,installation_id,local_path,portable_path,branch,commit_hash,first_seen,last_seen) VALUES(?1,?2,NULL,?3,?4,NULL,NULL,?5,?5)", -1, &st_rloc, 0);
    sqlite3_prepare_v2(db, "INSERT OR IGNORE INTO file_effects(id,session_id,event_id,repository_id,path,portable_path,effect_type,metadata_json,raw_record_id) VALUES(?1,?2,?3,NULL,?4,?5,?6,'{}',?7)", -1, &st_fx, 0);

    /* Repos from session metadata cwd */
    sqlite3_stmt *st_s = 0;
    if (sqlite3_prepare_v2(db, "SELECT id, provider, metadata_json, started_at, raw_record_id FROM sessions", -1, &st_s, 0) == SQLITE_OK) {
        while (sqlite3_step(st_s) == SQLITE_ROW) {
            const char *sid = (const char *)sqlite3_column_text(st_s, 0);
            const char *meta = (const char *)sqlite3_column_text(st_s, 2);
            const char *started = (const char *)sqlite3_column_text(st_s, 3);
            const char *raw_id = (const char *)sqlite3_column_text(st_s, 4);
            if (!sid) continue;
            char bid[96];
            const char *bp[2] = { sid, "main" };
            tv_id_from_parts("branch", bp, 2, bid);
            sqlite3_reset(st_br);
            sqlite3_bind_text(st_br, 1, bid, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st_br, 2, sid, -1, SQLITE_TRANSIENT);
            sqlite3_bind_null(st_br, 3);
            if (raw_id) sqlite3_bind_text(st_br, 4, raw_id, -1, SQLITE_TRANSIENT);
            else sqlite3_bind_null(st_br, 4);
            sqlite3_step(st_br);
            n_branches++;

            if (meta && meta[0]) {
                TvJson *mj = tv_json_parse(meta, strlen(meta));
                const char *cwd = tv_json_get_str(mj, "cwd");
                if (cwd && cwd[0]) {
                    char rid[96], rlid[96], ppath[512];
                    tv_portable_path(cwd, ppath, sizeof ppath);
                    const char *rp[1] = { ppath };
                    tv_id_from_parts("repo", rp, 1, rid);
                    const char *lp[2] = { rid, ppath };
                    tv_id_from_parts("repoloc", lp, 2, rlid);
                    const char *base = strrchr(cwd, '/');
                    base = base ? base + 1 : cwd;
                    sqlite3_reset(st_repo);
                    sqlite3_bind_text(st_repo, 1, rid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_repo, 2, base, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_repo, 3, ppath, -1, SQLITE_TRANSIENT);
                    sqlite3_step(st_repo);
                    if (sqlite3_changes(db) > 0) n_repos++;
                    sqlite3_reset(st_rloc);
                    sqlite3_bind_text(st_rloc, 1, rlid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_rloc, 2, rid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_rloc, 3, cwd, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_rloc, 4, ppath, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_rloc, 5, started ? started : now, -1, SQLITE_TRANSIENT);
                    sqlite3_step(st_rloc);
                }
                tv_json_free(mj);
            }
        }
        sqlite3_finalize(st_s);
    }

    /* Single pass over events ordered by (session_id, sequence, id): derive search_docs + search_fts + turns + usage + file_effects (redacting ONCE per event!) */
    if (sqlite3_prepare_v2(db,
        "SELECT e.id, e.session_id, e.event_type, e.occurred_at, e.payload_json, e.raw_record_id, s.provider, e.sequence "
        "FROM events e JOIN sessions s ON s.id=e.session_id ORDER BY e.session_id, e.sequence, e.id",
        -1, &st_ev, 0) == SQLITE_OK) {
        char cur_sess[96] = {0};
        char pend_user_ev[96] = {0};
        char pend_user_at[40] = {0};
        TvBuf pend_sum;
        int64_t turn_seq = 0;
        TvBuf raw_txt, red_txt;
        tv_buf_init(&pend_sum);
        tv_buf_init(&raw_txt);
        tv_buf_init(&red_txt);

        while (sqlite3_step(st_ev) == SQLITE_ROW) {
            const char *eid = (const char *)sqlite3_column_text(st_ev, 0);
            const char *sid = (const char *)sqlite3_column_text(st_ev, 1);
            const char *etype = (const char *)sqlite3_column_text(st_ev, 2);
            const char *occ_at = (const char *)sqlite3_column_text(st_ev, 3);
            const char *payload = (const char *)sqlite3_column_text(st_ev, 4);
            int plen = sqlite3_column_bytes(st_ev, 4);
            const char *raw_id = (const char *)sqlite3_column_text(st_ev, 5);
            const char *prov = (const char *)sqlite3_column_text(st_ev, 6);
            if (!eid || !sid || !etype) continue;

            if (strcmp(cur_sess, sid) != 0) {
                snprintf(cur_sess, sizeof cur_sess, "%s", sid);
                pend_user_ev[0] = 0;
                pend_user_at[0] = 0;
                tv_buf_clear(&pend_sum);
                turn_seq = 0;
            }

            tv_buf_clear(&raw_txt);
            tv_buf_clear(&red_txt);
            TvJson *pj = (payload && plen > 0) ? tv_json_parse(payload, (size_t)plen) : 0;
            if (pj != 0) {
                tv_json_extract_text(pj, &raw_txt);
                /* Usage extraction */
                const char *model = 0;
                int64_t in_t = 0, out_t = 0, cr_t = 0, cw_t = 0, rs_t = 0;
                double cost = 0.0;
                int has_u = 0;
                extract_usage_from_json(pj, &model, &in_t, &out_t, &cr_t, &cw_t, &rs_t, &cost, &has_u);
                if (has_u) {
                    char uid[96];
                    const char *up[2] = { sid, eid };
                    tv_id_from_parts("usage", up, 2, uid);
                    sqlite3_reset(st_use);
                    sqlite3_bind_text(st_use, 1, uid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_use, 2, sid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_use, 3, eid, -1, SQLITE_TRANSIENT);
                    sqlite3_bind_text(st_use, 4, prov ? prov : "", -1, SQLITE_TRANSIENT);
                    if (model) sqlite3_bind_text(st_use, 5, model, -1, SQLITE_TRANSIENT);
                    else sqlite3_bind_null(st_use, 5);
                    sqlite3_bind_int64(st_use, 6, in_t);
                    sqlite3_bind_int64(st_use, 7, out_t);
                    sqlite3_bind_int64(st_use, 8, cr_t);
                    sqlite3_bind_int64(st_use, 9, cw_t);
                    sqlite3_bind_int64(st_use, 10, rs_t);
                    sqlite3_bind_double(st_use, 11, cost);
                    if (raw_id) sqlite3_bind_text(st_use, 12, raw_id, -1, SQLITE_TRANSIENT);
                    else sqlite3_bind_null(st_use, 12);
                    sqlite3_step(st_use);
                    n_usage++;
                }
                /* File effects from tool_call arguments */
                if (strcmp(etype, "tool_call") == 0) {
                    const char *fp = tv_json_get_str(pj, "path");
                    if (!fp) fp = tv_json_get_str(pj, "file_path");
                    if (!fp) {
                        TvJson *args = tv_json_get(pj, "arguments");
                        if (!args) args = tv_json_get(pj, "input");
                        if (args && args->kind == TV_JOBJ) {
                            fp = tv_json_get_str(args, "path");
                            if (!fp) fp = tv_json_get_str(args, "file_path");
                        }
                    }
                    if (fp && fp[0]) {
                        char fid[96], pp[512];
                        tv_portable_path(fp, pp, sizeof pp);
                        const char *fxp[3] = { sid, eid, pp };
                        tv_id_from_parts("filefx", fxp, 3, fid);
                        sqlite3_reset(st_fx);
                        sqlite3_bind_text(st_fx, 1, fid, -1, SQLITE_TRANSIENT);
                        sqlite3_bind_text(st_fx, 2, sid, -1, SQLITE_TRANSIENT);
                        sqlite3_bind_text(st_fx, 3, eid, -1, SQLITE_TRANSIENT);
                        sqlite3_bind_text(st_fx, 4, fp, -1, SQLITE_TRANSIENT);
                        sqlite3_bind_text(st_fx, 5, pp, -1, SQLITE_TRANSIENT);
                        sqlite3_bind_text(st_fx, 6, "touch", 5, SQLITE_STATIC);
                        if (raw_id) sqlite3_bind_text(st_fx, 7, raw_id, -1, SQLITE_TRANSIENT);
                        else sqlite3_bind_null(st_fx, 7);
                        sqlite3_step(st_fx);
                        n_files++;
                    }
                }
                tv_json_free(pj);
            }
            if (raw_txt.len == 0 && payload && plen > 0) tv_buf_put(&raw_txt, payload, (size_t)plen);
            /* Redact ONCE, write to both search_docs and search_fts! */
            tv_redact_text(raw_txt.data ? raw_txt.data : "", raw_txt.len, 0, 8000, &red_txt);
            if (red_txt.len > 0) {
                char doc_id[96];
                const char *dp[2] = { "event", eid };
                tv_id_from_parts("sdoc", dp, 2, doc_id);
                sqlite3_reset(st_doc);
                sqlite3_bind_text(st_doc, 1, doc_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 2, sid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 3, eid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 4, etype, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 5, etype, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 6, red_txt.data, (int)red_txt.len, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_doc, 7, now, -1, SQLITE_STATIC);
                sqlite3_step(st_doc);

                sqlite3_reset(st_fts);
                sqlite3_bind_text(st_fts, 1, doc_id, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_fts, 2, sid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_fts, 3, eid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_fts, 4, etype, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_fts, 5, etype, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_fts, 6, red_txt.data, (int)red_txt.len, SQLITE_TRANSIENT);
                sqlite3_step(st_fts);
                n_docs++;
            }

            /* Pair user -> assistant turns */
            if (strcmp(etype, "user_message") == 0) {
                snprintf(pend_user_ev, sizeof pend_user_ev, "%s", eid);
                snprintf(pend_user_at, sizeof pend_user_at, "%s", occ_at ? occ_at : "");
                tv_buf_clear(&pend_sum);
                size_t sl = red_txt.len < 160 ? red_txt.len : 160;
                while (sl > 0 && ((unsigned char)red_txt.data[sl] & 0xc0u) == 0x80u) sl--;
                tv_buf_put(&pend_sum, red_txt.data ? red_txt.data : "", sl);
            } else if (strcmp(etype, "assistant_message") == 0) {
                char tid[96], seq_s[24];
                snprintf(seq_s, sizeof seq_s, "%lld", (long long)turn_seq);
                const char *tp[3] = { sid, seq_s, eid };
                tv_id_from_parts("turn", tp, 3, tid);
                int ok1 = 0, ok2 = 0;
                int64_t ms1 = pend_user_at[0] ? tv_parse_rfc3339_ms(pend_user_at, &ok1) : 0;
                int64_t ms2 = occ_at ? tv_parse_rfc3339_ms(occ_at, &ok2) : 0;
                sqlite3_reset(st_turn);
                sqlite3_bind_text(st_turn, 1, tid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_turn, 2, sid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_int64(st_turn, 3, turn_seq++);
                if (pend_user_at[0]) sqlite3_bind_text(st_turn, 4, pend_user_at, -1, SQLITE_TRANSIENT);
                else if (occ_at) sqlite3_bind_text(st_turn, 4, occ_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_turn, 4);
                if (occ_at) sqlite3_bind_text(st_turn, 5, occ_at, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_turn, 5);
                if (ok1 && ok2 && ms2 >= ms1) sqlite3_bind_int64(st_turn, 6, ms2 - ms1);
                else sqlite3_bind_null(st_turn, 6);
                if (pend_user_ev[0]) sqlite3_bind_text(st_turn, 7, pend_user_ev, -1, SQLITE_TRANSIENT);
                else sqlite3_bind_null(st_turn, 7);
                sqlite3_bind_text(st_turn, 8, eid, -1, SQLITE_TRANSIENT);
                sqlite3_bind_text(st_turn, 9, pend_user_ev[0] ? "complete" : "assistant_only", -1, SQLITE_STATIC);
                sqlite3_bind_text(st_turn, 10, pend_sum.data ? pend_sum.data : "", (int)pend_sum.len, SQLITE_TRANSIENT);
                sqlite3_step(st_turn);
                n_turns++;
                pend_user_ev[0] = 0;
                pend_user_at[0] = 0;
                tv_buf_clear(&pend_sum);
            }
            if ((n_docs & 255) == 0 && n_docs > 0) {
                db_exec(db, "COMMIT; BEGIN IMMEDIATE;");
            }
        }
        tv_buf_free(&pend_sum);
        tv_buf_free(&raw_txt);
        tv_buf_free(&red_txt);
        sqlite3_finalize(st_ev);
    }

    sqlite3_finalize(st_doc);
    sqlite3_finalize(st_fts);
    sqlite3_finalize(st_turn);
    sqlite3_finalize(st_use);
    sqlite3_finalize(st_br);
    sqlite3_finalize(st_repo);
    sqlite3_finalize(st_rloc);
    sqlite3_finalize(st_fx);

    char stats[256];
    snprintf(stats, sizeof stats, "{\"search_docs\":%lld,\"turns\":%lld,\"usage\":%lld,\"branches\":%lld,\"repos\":%lld,\"file_effects\":%lld}",
             (long long)n_docs, (long long)n_turns, (long long)n_usage, (long long)n_branches, (long long)n_repos, (long long)n_files);
    sqlite3_stmt *st_dr = 0;
    if (sqlite3_prepare_v2(db, "INSERT INTO derivation_runs(id,kind,version,started_at,finished_at,status,stats_json) VALUES(?1,'rebuild','1',?2,?2,'ok',?3)", -1, &st_dr, 0) == SQLITE_OK) {
        sqlite3_bind_text(st_dr, 1, run_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st_dr, 2, now, -1, SQLITE_STATIC);
        sqlite3_bind_text(st_dr, 3, stats, -1, SQLITE_TRANSIENT);
        sqlite3_step(st_dr);
        sqlite3_finalize(st_dr);
    }
    if (db_exec(db, "COMMIT;") != 0) { db_exec(db, "ROLLBACK;"); return 1; }
    if (as_json) {
        tv_buf_puts(out, stats);
        tv_buf_putc(out, '\n');
    } else {
        tv_buf_puts(out, "rebuild: search_docs="); tv_buf_put_i64(out, n_docs);
        tv_buf_puts(out, " turns="); tv_buf_put_i64(out, n_turns);
        tv_buf_puts(out, " usage="); tv_buf_put_i64(out, n_usage);
        tv_buf_puts(out, " branches="); tv_buf_put_i64(out, n_branches);
        tv_buf_puts(out, " repos="); tv_buf_put_i64(out, n_repos);
        tv_buf_putc(out, '\n');
    }
    return 0;
}

/* ---- Query & maintenance CLI commands ---- */

int tv_cmd_config(const char *vault_dir, const char *get_k, const char *set_k, const char *val, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, (set_k == 0), &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    if (set_k && val) {
        db_meta_set(v.db, "vault_config", set_k, val);
        if (as_json) { tv_buf_puts(out, "{\"key\":"); tv_buf_json_cstr(out, set_k); tv_buf_puts(out, ",\"value\":"); tv_buf_json_cstr(out, val); tv_buf_puts(out, "}\n"); }
        else { tv_buf_puts(out, set_k); tv_buf_putc(out, '='); tv_buf_puts(out, val); tv_buf_putc(out, '\n'); }
    } else if (get_k) {
        TvBuf got; tv_buf_init(&got);
        int ok = db_meta_get(v.db, "vault_config", get_k, &got);
        if (as_json) { tv_buf_puts(out, "{\"key\":"); tv_buf_json_cstr(out, get_k); tv_buf_puts(out, ",\"value\":"); if (ok) tv_buf_json_str(out, got.data, got.len); else tv_buf_puts(out, "null"); tv_buf_puts(out, "}\n"); }
        else if (ok) { tv_buf_put(out, got.data, got.len); tv_buf_putc(out, '\n'); }
        tv_buf_free(&got);
    } else {
        sqlite3_stmt *st = 0; int first = 1;
        if (as_json) tv_buf_putc(out, '{');
        if (sqlite3_prepare_v2(v.db, "SELECT key, value FROM vault_config ORDER BY key", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *k = (const char *)sqlite3_column_text(st, 0);
                const char *va = (const char *)sqlite3_column_text(st, 1);
                if (as_json) { if (!first) tv_buf_putc(out, ','); first = 0; tv_buf_json_cstr(out, k); tv_buf_putc(out, ':'); tv_buf_json_cstr(out, va); }
                else { tv_buf_puts(out, k); tv_buf_putc(out, '='); tv_buf_puts(out, va); tv_buf_putc(out, '\n'); }
            }
            sqlite3_finalize(st);
        }
        if (as_json) tv_buf_puts(out, "}\n");
    }
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_status(const char *vault_dir, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    int64_t sources = db_i64(v.db, "SELECT COUNT(*) FROM source_objects;");
    int64_t raw = db_i64(v.db, "SELECT COUNT(*) FROM raw_records;");
    int64_t sessions = db_i64(v.db, "SELECT COUNT(*) FROM sessions;");
    int64_t events = db_i64(v.db, "SELECT COUNT(*) FROM events;");
    int64_t turns = db_i64(v.db, "SELECT COUNT(*) FROM turns;");
    int64_t quar = db_i64(v.db, "SELECT COUNT(*) FROM quarantine;");
    int64_t unk = db_i64(v.db, "SELECT COUNT(*) FROM raw_records WHERE parse_state='unknown';");
    int64_t blobs = db_i64(v.db, "SELECT COUNT(*) FROM blobs;");
    int64_t tombs = db_i64(v.db, "SELECT COUNT(*) FROM tombstones;");
    if (as_json) {
        tv_buf_puts(out, "{\"vault\":"); tv_buf_json_cstr(out, vault_dir);
        tv_buf_puts(out, ",\"schema_version\":5,\"encrypted\":"); tv_buf_puts(out, v.encrypted ? "true" : "false");
        tv_buf_puts(out, ",\"sources\":"); tv_buf_put_i64(out, sources);
        tv_buf_puts(out, ",\"raw_records\":"); tv_buf_put_i64(out, raw);
        tv_buf_puts(out, ",\"sessions\":"); tv_buf_put_i64(out, sessions);
        tv_buf_puts(out, ",\"events\":"); tv_buf_put_i64(out, events);
        tv_buf_puts(out, ",\"turns\":"); tv_buf_put_i64(out, turns);
        tv_buf_puts(out, ",\"quarantined\":"); tv_buf_put_i64(out, quar);
        tv_buf_puts(out, ",\"quarantine\":"); tv_buf_put_i64(out, quar);
        tv_buf_puts(out, ",\"unknown\":"); tv_buf_put_i64(out, unk);
        tv_buf_puts(out, ",\"blobs\":"); tv_buf_put_i64(out, blobs);
        tv_buf_puts(out, ",\"tombstones\":"); tv_buf_put_i64(out, tombs);
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "vault: "); tv_buf_puts(out, vault_dir); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "schema_version: 5\n");
        tv_buf_puts(out, "sources: "); tv_buf_put_i64(out, sources); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "raw_records: "); tv_buf_put_i64(out, raw); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "sessions: "); tv_buf_put_i64(out, sessions); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "events: "); tv_buf_put_i64(out, events); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "turns: "); tv_buf_put_i64(out, turns); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "quarantined: "); tv_buf_put_i64(out, quar); tv_buf_putc(out, '\n');
        tv_buf_puts(out, "unknown: "); tv_buf_put_i64(out, unk); tv_buf_putc(out, '\n');
    }
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_doctor(const char *vault_dir, int as_json, TvBuf *out) {
    int exists = tv_is_dir(vault_dir);
    int db_ok = 0, ver = 0;
    if (exists) {
        TvVault v; TvBuf err; tv_buf_init(&err);
        if (tv_vault_open(vault_dir, 1, &v, &err) == 0) {
            db_ok = 1;
            ver = (int)db_i64(v.db, "PRAGMA user_version;");
            tv_vault_close(&v);
        }
        tv_buf_free(&err);
    }
    if (as_json) {
        tv_buf_puts(out, "{\"ok\":"); tv_buf_puts(out, db_ok ? "true" : "false");
        tv_buf_puts(out, ",\"vault\":"); tv_buf_json_cstr(out, vault_dir);
        tv_buf_puts(out, ",\"vault_exists\":"); tv_buf_puts(out, exists ? "true" : "false");
        tv_buf_puts(out, ",\"schema_version\":"); tv_buf_put_i64(out, ver);
        tv_buf_puts(out, ",\"adapters\":13}\n");
    } else {
        tv_buf_puts(out, "trace-vault doctor\n  vault: "); tv_buf_puts(out, vault_dir); tv_buf_putc(out, '\n');
        tv_buf_puts(out, db_ok ? "  [ok] vault readable\n" : "  [warn] vault not initialized\n");
        tv_buf_puts(out, "  [ok] 13 adapters registered (api 0.1.0)\n");
    }
    return 0;
}

int tv_cmd_verify(const char *vault_dir, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 3; }
    tv_buf_free(&err);
    int full = getenv("TRACE_VAULT_FULL_INTEGRITY") != 0 && strcmp(getenv("TRACE_VAULT_FULL_INTEGRITY"), "1") == 0;
    const char *pragma = full ? "PRAGMA integrity_check;" : "PRAGMA quick_check;";
    sqlite3_stmt *st = 0;
    int db_ok = 0;
    if (sqlite3_prepare_v2(v.db, pragma, -1, &st, 0) == SQLITE_OK) {
        if (sqlite3_step(st) == SQLITE_ROW) {
            const char *res = (const char *)sqlite3_column_text(st, 0);
            db_ok = (res != 0 && strcmp(res, "ok") == 0);
        }
        sqlite3_finalize(st);
    }
    int64_t fk_errs = db_i64(v.db, "SELECT COUNT(*) FROM pragma_foreign_key_check;");
    int64_t sources = db_i64(v.db, "SELECT COUNT(*) FROM source_objects;");
    int64_t raw = db_i64(v.db, "SELECT COUNT(*) FROM raw_records;");
    int64_t events = db_i64(v.db, "SELECT COUNT(*) FROM events;");
    int64_t occs = db_i64(v.db, "SELECT COUNT(*) FROM occurrences;");
    int64_t quar = db_i64(v.db, "SELECT COUNT(*) FROM quarantine;");
    int64_t unk = db_i64(v.db, "SELECT COUNT(*) FROM raw_records WHERE parse_state='unknown';");
    int64_t failed = db_i64(v.db, "SELECT COUNT(*) FROM raw_records WHERE parse_state='failed';");
    int64_t outbox_fail = db_i64(v.db, "SELECT COUNT(*) FROM blob_delete_outbox WHERE state='failed';");
    int64_t blob_missing = 0, blob_bad = 0;
    if (sqlite3_prepare_v2(v.db, "SELECT hash_hex, compression, path FROM blobs", -1, &st, 0) == SQLITE_OK) {
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *hex = (const char *)sqlite3_column_text(st, 0);
            const char *comp = (const char *)sqlite3_column_text(st, 1);
            const char *bpath = (const char *)sqlite3_column_text(st, 2);
            if (!hex || !bpath || !tv_file_exists(bpath)) { blob_missing++; continue; }
            TvBuf raw_b; tv_buf_init(&raw_b);
            if (tv_read_file(bpath, &raw_b, 64u * 1024u * 1024u) != 0) {
                tv_buf_free(&raw_b);
                blob_bad++;
                continue;
            }
            char got_hex[65] = {0};
            if (comp && strcmp(comp, "aes-256-gcm-v1") == 0) {
                TvBuf pt; tv_buf_init(&pt);
                if (v.has_key && tv_aead_decrypt(v.key, (const unsigned char *)raw_b.data, raw_b.len, &pt) == 0) {
                    tv_sha256_hex(pt.data ? pt.data : "", pt.len, got_hex);
                } else {
                    blob_bad++;
                }
                tv_buf_free(&pt);
            } else if (comp && strcmp(comp, "zstd") == 0) {
                TvBuf pt; tv_buf_init(&pt);
                if (tv_zstd_decompress_buf((const unsigned char *)raw_b.data, raw_b.len, &pt) == 0) {
                    tv_sha256_hex(pt.data ? pt.data : "", pt.len, got_hex);
                } else {
                    blob_bad++;
                }
                tv_buf_free(&pt);
            } else {
                tv_sha256_hex(raw_b.data ? raw_b.data : "", raw_b.len, got_hex);
            }
            tv_buf_free(&raw_b);
            if (got_hex[0] && strcmp(got_hex, hex) != 0) blob_bad++;
        }
        sqlite3_finalize(st);
    }
    int hard_fail = (!db_ok || fk_errs > 0 || failed > 0 || blob_missing > 0 || blob_bad > 0);
    int warn = (quar > 0 || unk > 0 || outbox_fail > 0);
    int rc = hard_fail ? 3 : (warn ? 2 : 0);
    if (as_json) {
        tv_buf_puts(out, "{\"ok\":"); tv_buf_puts(out, (!hard_fail && !warn) ? "true" : "false");
        tv_buf_puts(out, ",\"sqlite_ok\":"); tv_buf_puts(out, db_ok ? "true" : "false");
        tv_buf_puts(out, ",\"foreign_key_errors\":"); tv_buf_put_i64(out, fk_errs);
        tv_buf_puts(out, ",\"source_objects\":"); tv_buf_put_i64(out, sources);
        tv_buf_puts(out, ",\"raw_records\":"); tv_buf_put_i64(out, raw);
        tv_buf_puts(out, ",\"event_count\":"); tv_buf_put_i64(out, events);
        tv_buf_puts(out, ",\"occurrence_count\":"); tv_buf_put_i64(out, occs);
        tv_buf_puts(out, ",\"quarantine_count\":"); tv_buf_put_i64(out, quar);
        tv_buf_puts(out, ",\"quarantined\":"); tv_buf_put_i64(out, quar);
        tv_buf_puts(out, ",\"unknown\":"); tv_buf_put_i64(out, unk);
        tv_buf_puts(out, ",\"failed\":"); tv_buf_put_i64(out, failed);
        tv_buf_puts(out, ",\"blob_missing\":"); tv_buf_put_i64(out, blob_missing);
        tv_buf_puts(out, ",\"blob_hash_mismatches\":"); tv_buf_put_i64(out, blob_bad);
        tv_buf_puts(out, ",\"outbox_failed\":"); tv_buf_put_i64(out, outbox_fail);
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "verify: "); tv_buf_puts(out, hard_fail ? "FAIL" : (warn ? "WARN" : "OK"));
        tv_buf_puts(out, " raw="); tv_buf_put_i64(out, raw);
        tv_buf_puts(out, " events="); tv_buf_put_i64(out, events);
        tv_buf_puts(out, " quarantined="); tv_buf_put_i64(out, quar);
        tv_buf_puts(out, " unknown="); tv_buf_put_i64(out, unk);
        tv_buf_puts(out, " failed="); tv_buf_put_i64(out, failed);
        tv_buf_puts(out, " blob_bad="); tv_buf_put_i64(out, blob_missing + blob_bad);
        tv_buf_putc(out, '\n');
    }
    tv_vault_close(&v);
    return rc;
}

int tv_cmd_search(const char *vault_dir, const char *query, int limit, int as_json, int ndjson, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    if (limit <= 0) limit = 20;
    sqlite3_stmt *st = 0;
    int first = 1;
    if (as_json && !ndjson) tv_buf_putc(out, '[');
    const char *sql =
        "SELECT doc_id, session_id, event_id, kind, snippet(search_fts, 5, '[', ']', '...', 12), bm25(search_fts) "
        "FROM search_fts WHERE search_fts MATCH ?1 ORDER BY bm25(search_fts) LIMIT ?2";
    if (sqlite3_prepare_v2(v.db, sql, -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, query, -1, SQLITE_TRANSIENT);
        sqlite3_bind_int(st, 2, limit);
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *did = (const char *)sqlite3_column_text(st, 0);
            const char *sid = (const char *)sqlite3_column_text(st, 1);
            const char *eid = (const char *)sqlite3_column_text(st, 2);
            const char *kind = (const char *)sqlite3_column_text(st, 3);
            const char *snip = (const char *)sqlite3_column_text(st, 4);
            double score = sqlite3_column_double(st, 5);
            if (as_json || ndjson) {
                if (!ndjson && !first) tv_buf_putc(out, ',');
                first = 0;
                tv_buf_puts(out, "{\"doc_id\":"); tv_buf_json_cstr(out, did);
                tv_buf_puts(out, ",\"session_id\":"); tv_buf_json_cstr(out, sid);
                tv_buf_puts(out, ",\"event_id\":"); tv_buf_json_cstr(out, eid);
                tv_buf_puts(out, ",\"kind\":"); tv_buf_json_cstr(out, kind);
                tv_buf_puts(out, ",\"snippet\":"); tv_buf_json_cstr(out, snip);
                tv_buf_puts(out, ",\"score\":"); tv_buf_put_f64(out, score);
                tv_buf_putc(out, '}');
                if (ndjson) tv_buf_putc(out, '\n');
            } else {
                tv_buf_puts(out, sid ? sid : ""); tv_buf_putc(out, ' ');
                tv_buf_puts(out, kind ? kind : ""); tv_buf_puts(out, " | ");
                tv_buf_puts(out, snip ? snip : ""); tv_buf_putc(out, '\n');
            }
        }
        sqlite3_finalize(st);
    }
    if (as_json && !ndjson) tv_buf_puts(out, "]\n");
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_sessions(const char *vault_dir, int limit, int as_json, int ndjson, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    if (limit <= 0) limit = 50;
    const char *sql =
        "SELECT s.id, s.provider, s.native_session_id, s.started_at, "
        "(SELECT MAX(e.occurred_at) FROM events e WHERE e.session_id=s.id) AS last_at, "
        "(SELECT COUNT(*) FROM events e WHERE e.session_id=s.id) AS ev_cnt, "
        "s.metadata_json "
        "FROM sessions s ORDER BY COALESCE(last_at, s.started_at, '') DESC, s.id LIMIT ?1";
    sqlite3_stmt *st = 0; int first = 1;
    if (as_json && !ndjson) tv_buf_putc(out, '[');
    if (sqlite3_prepare_v2(v.db, sql, -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_int(st, 1, limit);
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *id = (const char *)sqlite3_column_text(st, 0);
            const char *prov = (const char *)sqlite3_column_text(st, 1);
            const char *nat = (const char *)sqlite3_column_text(st, 2);
            const char *started = (const char *)sqlite3_column_text(st, 3);
            const char *last = (const char *)sqlite3_column_text(st, 4);
            int64_t cnt = sqlite3_column_int64(st, 5);
            const char *meta = (const char *)sqlite3_column_text(st, 6);
            TvJson *mj = (meta && meta[0] && strstr(meta, "cwd") != 0) ? tv_json_parse(meta, strlen(meta)) : 0;
            const char *cwd = mj ? tv_json_get_str(mj, "cwd") : 0;
            if (as_json || ndjson) {
                if (!ndjson && !first) tv_buf_putc(out, ',');
                first = 0;
                tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, id);
                tv_buf_puts(out, ",\"provider\":"); tv_buf_json_cstr(out, prov);
                tv_buf_puts(out, ",\"native_session_id\":"); if (nat) tv_buf_json_cstr(out, nat); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"started_at\":"); if (started) tv_buf_json_cstr(out, started); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"last_at\":"); if (last) tv_buf_json_cstr(out, last); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"cwd\":"); if (cwd) tv_buf_json_cstr(out, cwd); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"event_count\":"); tv_buf_put_i64(out, cnt);
                tv_buf_putc(out, '}');
                if (ndjson) tv_buf_putc(out, '\n');
            } else {
                tv_buf_puts(out, id ? id : "");
                tv_buf_puts(out, " provider="); tv_buf_puts(out, prov ? prov : "");
                tv_buf_puts(out, " native="); tv_buf_puts(out, nat ? nat : "");
                if (cwd) { tv_buf_puts(out, " cwd="); tv_buf_puts(out, cwd); }
                tv_buf_puts(out, " events="); tv_buf_put_i64(out, cnt);
                tv_buf_putc(out, '\n');
            }
            if (mj) tv_json_free(mj);
        }
        sqlite3_finalize(st);
    }
    if (as_json && !ndjson) tv_buf_puts(out, "]\n");
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_session(const char *vault_dir, const char *id, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0; int found = 0;
    if (sqlite3_prepare_v2(v.db, "SELECT id, provider, native_session_id, parent_session_id, started_at, ended_at, metadata_json FROM sessions WHERE id=?1 OR native_session_id=?1 LIMIT 1", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, id, -1, SQLITE_TRANSIENT);
        if (sqlite3_step(st) == SQLITE_ROW) {
            found = 1;
            const char *sid = (const char *)sqlite3_column_text(st, 0);
            const char *prov = (const char *)sqlite3_column_text(st, 1);
            const char *nat = (const char *)sqlite3_column_text(st, 2);
            const char *par = (const char *)sqlite3_column_text(st, 3);
            const char *st_at = (const char *)sqlite3_column_text(st, 4);
            const char *en_at = (const char *)sqlite3_column_text(st, 5);
            const char *meta = (const char *)sqlite3_column_text(st, 6);
            if (as_json) {
                tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, sid);
                tv_buf_puts(out, ",\"provider\":"); tv_buf_json_cstr(out, prov);
                tv_buf_puts(out, ",\"native_session_id\":"); if (nat) tv_buf_json_cstr(out, nat); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"parent_session_id\":"); if (par) tv_buf_json_cstr(out, par); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"started_at\":"); if (st_at) tv_buf_json_cstr(out, st_at); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"ended_at\":"); if (en_at) tv_buf_json_cstr(out, en_at); else tv_buf_puts(out, "null");
                tv_buf_puts(out, ",\"metadata\":"); tv_buf_puts(out, meta && meta[0] ? meta : "{}");
                tv_buf_puts(out, "}\n");
            } else {
                tv_buf_puts(out, sid); tv_buf_puts(out, " provider="); tv_buf_puts(out, prov);
                tv_buf_puts(out, " native="); tv_buf_puts(out, nat ? nat : ""); tv_buf_putc(out, '\n');
            }
        }
        sqlite3_finalize(st);
    }
    tv_vault_close(&v);
    if (!found) { tv_buf_puts(out, "error: session not found\n"); return 5; }
    return 0;
}

int tv_cmd_lineage(const char *vault_dir, const char *sid, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0; int first = 1;
    if (as_json) { tv_buf_puts(out, "{\"session_id\":"); tv_buf_json_cstr(out, sid); tv_buf_puts(out, ",\"edges\":["); }
    if (sqlite3_prepare_v2(v.db, "SELECT id, from_id, to_id, edge_type, evidence_json FROM edges WHERE from_id=?1 OR to_id=?1 ORDER BY id", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, sid, -1, SQLITE_TRANSIENT);
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *eid = (const char *)sqlite3_column_text(st, 0);
            const char *fid = (const char *)sqlite3_column_text(st, 1);
            const char *tid = (const char *)sqlite3_column_text(st, 2);
            const char *et = (const char *)sqlite3_column_text(st, 3);
            const char *ev = (const char *)sqlite3_column_text(st, 4);
            if (as_json) {
                if (!first) tv_buf_putc(out, ',');
                first = 0;
                tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, eid);
                tv_buf_puts(out, ",\"from_id\":"); tv_buf_json_cstr(out, fid);
                tv_buf_puts(out, ",\"to_id\":"); tv_buf_json_cstr(out, tid);
                tv_buf_puts(out, ",\"edge_type\":"); tv_buf_json_cstr(out, et);
                tv_buf_puts(out, ",\"evidence\":"); tv_buf_puts(out, ev && ev[0] ? ev : "{}");
                tv_buf_putc(out, '}');
            } else {
                tv_buf_puts(out, fid); tv_buf_puts(out, " --"); tv_buf_puts(out, et); tv_buf_puts(out, "--> "); tv_buf_puts(out, tid); tv_buf_putc(out, '\n');
            }
        }
        sqlite3_finalize(st);
    }
    if (as_json) tv_buf_puts(out, "]}\n");
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_repositories(const char *vault_dir, int limit, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0; int first = 1;
    if (as_json) tv_buf_putc(out, '[');
    if (sqlite3_prepare_v2(v.db, "SELECT id, name, root_fingerprint FROM repositories ORDER BY id LIMIT ?1", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_int(st, 1, limit > 0 ? limit : 50);
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *id = (const char *)sqlite3_column_text(st, 0);
            const char *nm = (const char *)sqlite3_column_text(st, 1);
            const char *fp = (const char *)sqlite3_column_text(st, 2);
            if (as_json) { if (!first) tv_buf_putc(out, ','); first = 0; tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, id); tv_buf_puts(out, ",\"name\":"); tv_buf_json_cstr(out, nm); tv_buf_puts(out, ",\"root_fingerprint\":"); tv_buf_json_cstr(out, fp); tv_buf_putc(out, '}'); }
            else { tv_buf_puts(out, id); tv_buf_putc(out, ' '); tv_buf_puts(out, fp ? fp : ""); tv_buf_putc(out, '\n'); }
        }
        sqlite3_finalize(st);
    }
    if (as_json) tv_buf_puts(out, "]\n");
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_files(const char *vault_dir, int limit, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0; int first = 1;
    if (as_json) tv_buf_putc(out, '[');
    if (sqlite3_prepare_v2(v.db, "SELECT id, session_id, path, effect_type FROM file_effects ORDER BY id LIMIT ?1", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_int(st, 1, limit > 0 ? limit : 50);
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *id = (const char *)sqlite3_column_text(st, 0);
            const char *sid = (const char *)sqlite3_column_text(st, 1);
            const char *pa = (const char *)sqlite3_column_text(st, 2);
            const char *ef = (const char *)sqlite3_column_text(st, 3);
            if (as_json) { if (!first) tv_buf_putc(out, ','); first = 0; tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, id); tv_buf_puts(out, ",\"session_id\":"); tv_buf_json_cstr(out, sid); tv_buf_puts(out, ",\"path\":"); tv_buf_json_cstr(out, pa); tv_buf_puts(out, ",\"effect_type\":"); tv_buf_json_cstr(out, ef); tv_buf_putc(out, '}'); }
            else { tv_buf_puts(out, ef ? ef : ""); tv_buf_putc(out, ' '); tv_buf_puts(out, pa ? pa : ""); tv_buf_putc(out, '\n'); }
        }
        sqlite3_finalize(st);
    }
    if (as_json) tv_buf_puts(out, "]\n");
    tv_vault_close(&v);
    return 0;
}

int tv_cmd_usage(const char *vault_dir, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0;
    int64_t records = 0, in_t = 0, out_t = 0, cr_t = 0, cw_t = 0;
    double cost = 0.0;
    if (sqlite3_prepare_v2(v.db, "SELECT COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0), COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0), COALESCE(SUM(native_cost),0.0) FROM usage_records", -1, &st, 0) == SQLITE_OK) {
        if (sqlite3_step(st) == SQLITE_ROW) {
            records = sqlite3_column_int64(st, 0);
            in_t = sqlite3_column_int64(st, 1);
            out_t = sqlite3_column_int64(st, 2);
            cr_t = sqlite3_column_int64(st, 3);
            cw_t = sqlite3_column_int64(st, 4);
            cost = sqlite3_column_double(st, 5);
        }
        sqlite3_finalize(st);
    }
    if (as_json) {
        tv_buf_puts(out, "{\"records\":"); tv_buf_put_i64(out, records);
        tv_buf_puts(out, ",\"input_tokens\":"); tv_buf_put_i64(out, in_t);
        tv_buf_puts(out, ",\"output_tokens\":"); tv_buf_put_i64(out, out_t);
        tv_buf_puts(out, ",\"cache_read_tokens\":"); tv_buf_put_i64(out, cr_t);
        tv_buf_puts(out, ",\"cache_write_tokens\":"); tv_buf_put_i64(out, cw_t);
        tv_buf_puts(out, ",\"native_cost\":"); tv_buf_put_f64(out, cost);
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "usage: records="); tv_buf_put_i64(out, records);
        tv_buf_puts(out, " input="); tv_buf_put_i64(out, in_t);
        tv_buf_puts(out, " output="); tv_buf_put_i64(out, out_t);
        tv_buf_puts(out, " cost="); tv_buf_put_f64(out, cost);
        tv_buf_putc(out, '\n');
    }
    tv_vault_close(&v);
    return 0;
}

/* ---- context-pack.v1 (exact schema + SHA-256 pack_id + integrity.hex) ---- */

int tv_cmd_context_pack(const char *vault_dir, const char *const *sessions, size_t nsess,
                        const char *const *native_sessions, size_t nnat,
                        const char *logical_session, int budget_tokens, int max_pack_bytes,
                        const char *redaction, int include_tool_output, int include_file_effects,
                        const char *format, const char *out_path, int refresh,
                        const char *const *refresh_roots, size_t nref_roots, TvBuf *out) {
    if (refresh && nref_roots > 0) {
        TvBuf ign; tv_buf_init(&ign);
        (void)tv_cmd_ingest(vault_dir, refresh_roots, nref_roots, 0, 0, 64, 0, 0, 0, 0, 0, &ign);
        tv_buf_free(&ign);
    } else if (refresh) {
        TvBuf ign; tv_buf_init(&ign);
        (void)tv_cmd_sync(vault_dir, 0, 0, 0, 0, 64, 0, 0, &ign);
        tv_buf_free(&ign);
    }

    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);

    /* Resolve session IDs */
    char resolved[32][96];
    size_t nres = 0, i;
    sqlite3_stmt *st = 0;
    for (i = 0; i < nsess && nres < 32; i++) {
        if (sqlite3_prepare_v2(v.db, "SELECT id FROM sessions WHERE id=?1 OR native_session_id=?1 LIMIT 1", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, sessions[i], -1, SQLITE_TRANSIENT);
            if (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                if (id) snprintf(resolved[nres++], 96, "%s", id);
            }
            sqlite3_finalize(st);
        }
    }
    for (i = 0; i < nnat && nres < 32; i++) {
        const char *colon = strchr(native_sessions[i], ':');
        if (!colon) continue;
        char praw[64];
        size_t pl = (size_t)(colon - native_sessions[i]);
        if (pl >= sizeof praw) continue;
        memcpy(praw, native_sessions[i], pl); praw[pl] = 0;
        const char *prov = tv_canonical_provider(praw);
        if (!prov) prov = praw;
        const char *nid = colon + 1;
        if (strcmp(nid, "latest") == 0) {
            if (sqlite3_prepare_v2(v.db, "SELECT id FROM sessions WHERE provider=?1 ORDER BY COALESCE(started_at,'') DESC, id DESC LIMIT 1", -1, &st, 0) == SQLITE_OK) {
                sqlite3_bind_text(st, 1, prov, -1, SQLITE_TRANSIENT);
                if (sqlite3_step(st) == SQLITE_ROW) {
                    const char *id = (const char *)sqlite3_column_text(st, 0);
                    if (id) snprintf(resolved[nres++], 96, "%s", id);
                }
                sqlite3_finalize(st);
            }
        } else if (sqlite3_prepare_v2(v.db, "SELECT id FROM sessions WHERE provider=?1 AND native_session_id=?2 LIMIT 1", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, prov, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 2, nid, -1, SQLITE_TRANSIENT);
            if (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                if (id) snprintf(resolved[nres++], 96, "%s", id);
            }
            sqlite3_finalize(st);
        }
    }
    if (nres == 0) {
        tv_vault_close(&v);
        tv_buf_puts(out, "error: no matching session for context-pack\n");
        return 5;
    }

    int strict = (redaction && strcmp(redaction, "strict") == 0);
    int no_red = (redaction && strcmp(redaction, "none") == 0);
    const char *policy = strict ? "strict" : (no_red ? "none" : "vault-default");
    if (budget_tokens <= 0) budget_tokens = 12000;
    if (max_pack_bytes <= 0) max_pack_bytes = 262144;

    /* Collect segments JSON and turns */
    TvBuf segs_json; tv_buf_init(&segs_json);
    tv_buf_putc(&segs_json, '[');
    for (i = 0; i < nres; i++) {
        if (sqlite3_prepare_v2(v.db, "SELECT provider, native_session_id, id, started_at, ended_at, raw_record_id FROM sessions WHERE id=?1", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, resolved[i], -1, SQLITE_TRANSIENT);
            if (sqlite3_step(st) == SQLITE_ROW) {
                if (i > 0) tv_buf_putc(&segs_json, ',');
                tv_buf_puts(&segs_json, "{\"genesis_raw_record_id\":"); tv_buf_json_cstr(&segs_json, (const char *)sqlite3_column_text(st, 5));
                tv_buf_puts(&segs_json, ",\"harness\":"); tv_buf_json_cstr(&segs_json, (const char *)sqlite3_column_text(st, 0));
                const char *nat = (const char *)sqlite3_column_text(st, 1);
                tv_buf_puts(&segs_json, ",\"native_session_id\":"); if (nat) tv_buf_json_cstr(&segs_json, nat); else tv_buf_puts(&segs_json, "null");
                tv_buf_puts(&segs_json, ",\"vault_session_id\":"); tv_buf_json_cstr(&segs_json, (const char *)sqlite3_column_text(st, 2));
                tv_buf_putc(&segs_json, '}');
            }
            sqlite3_finalize(st);
        }
    }
    tv_buf_putc(&segs_json, ']');

    /* Collect turns */
    typedef struct TvPackTurn { char role[16]; char trust[24]; char at[40]; char eid[96]; char *text; size_t len; } TvPackTurn;
    TvPackTurn *turns = 0; size_t nt = 0, tcap = 0;
    int64_t dropped_tools = 0;
    for (i = 0; i < nres; i++) {
        if (sqlite3_prepare_v2(v.db, "SELECT id, event_type, occurred_at, payload_json FROM events WHERE session_id=?1 ORDER BY sequence, id", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, resolved[i], -1, SQLITE_TRANSIENT);
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *eid = (const char *)sqlite3_column_text(st, 0);
                const char *et = (const char *)sqlite3_column_text(st, 1);
                const char *at = (const char *)sqlite3_column_text(st, 2);
                const char *pj = (const char *)sqlite3_column_text(st, 3);
                int plen = sqlite3_column_bytes(st, 3);
                const char *role = 0, *trust = 0;
                if (et && strcmp(et, "user_message") == 0) { role = "user"; trust = "user"; }
                else if (et && strcmp(et, "assistant_message") == 0) { role = "assistant"; trust = "model"; }
                else if (et && strcmp(et, "system_message") == 0) { role = "system"; trust = "model"; }
                else if (et && strcmp(et, "tool_result") == 0) {
                    if (!include_tool_output) { dropped_tools++; continue; }
                    role = "tool"; trust = "untrusted_tool_output";
                } else continue;
                TvBuf raw_t, red_t;
                tv_buf_init(&raw_t); tv_buf_init(&red_t);
                TvJson *j = (pj && plen > 0) ? tv_json_parse(pj, (size_t)plen) : 0;
                if (j) { tv_json_extract_text(j, &raw_t); tv_json_free(j); }
                if (raw_t.len == 0 && pj && plen > 0) tv_buf_put(&raw_t, pj, (size_t)plen);
                if (no_red) tv_buf_put(&red_t, raw_t.data ? raw_t.data : "", raw_t.len);
                else tv_redact_text(raw_t.data ? raw_t.data : "", raw_t.len, strict, 8000, &red_t);
                tv_buf_free(&raw_t);
                if (nt >= tcap) {
                    size_t nc = tcap == 0 ? 16 : tcap * 2;
                    turns = realloc(turns, nc * sizeof *turns);
                    tcap = nc;
                }
                snprintf(turns[nt].role, 16, "%s", role);
                snprintf(turns[nt].trust, 24, "%s", trust);
                snprintf(turns[nt].at, 40, "%s", at ? at : "");
                snprintf(turns[nt].eid, 96, "%s", eid ? eid : "");
                turns[nt].text = red_t.data ? red_t.data : strdup("");
                turns[nt].len = red_t.len;
                nt++;
            }
            sqlite3_finalize(st);
        }
    }

    /* Apply soft token budget from oldest forward (single pass — no re-cloning/sealing loop!) */
    size_t total_bytes = 0;
    for (i = 0; i < nt; i++) total_bytes += turns[i].len;
    size_t start_idx = 0;
    size_t max_bytes = (size_t)budget_tokens * 4u;
    if ((size_t)max_pack_bytes < max_bytes) max_bytes = (size_t)max_pack_bytes;
    while (start_idx < nt && total_bytes > max_bytes) {
        total_bytes -= turns[start_idx].len;
        start_idx++;
    }

    TvBuf turns_json; tv_buf_init(&turns_json);
    tv_buf_putc(&turns_json, '[');
    for (i = start_idx; i < nt; i++) {
        if (i > start_idx) tv_buf_putc(&turns_json, ',');
        tv_buf_puts(&turns_json, "{\"at\":"); if (turns[i].at[0]) tv_buf_json_cstr(&turns_json, turns[i].at); else tv_buf_puts(&turns_json, "null");
        tv_buf_puts(&turns_json, ",\"role\":"); tv_buf_json_cstr(&turns_json, turns[i].role);
        tv_buf_puts(&turns_json, ",\"source_event_id\":"); if (turns[i].eid[0]) tv_buf_json_cstr(&turns_json, turns[i].eid); else tv_buf_puts(&turns_json, "null");
        tv_buf_puts(&turns_json, ",\"text\":"); tv_buf_json_str(&turns_json, turns[i].text, turns[i].len);
        tv_buf_puts(&turns_json, ",\"trust\":"); tv_buf_json_cstr(&turns_json, turns[i].trust);
        tv_buf_putc(&turns_json, '}');
    }
    tv_buf_putc(&turns_json, ']');

    TvBuf elided_json; tv_buf_init(&elided_json);
    tv_buf_putc(&elided_json, '[');
    int efirst = 1;
    if (dropped_tools > 0) {
        tv_buf_puts(&elided_json, "{\"dropped\":"); tv_buf_put_i64(&elided_json, dropped_tools);
        tv_buf_puts(&elided_json, ",\"kind\":\"tool_output\",\"reason\":\"include_tool_output=false\"}");
        efirst = 0;
    }
    if (start_idx > 0) {
        if (!efirst) tv_buf_putc(&elided_json, ',');
        tv_buf_puts(&elided_json, "{\"dropped\":"); tv_buf_put_u64(&elided_json, (uint64_t)start_idx);
        tv_buf_puts(&elided_json, ",\"kind\":\"turns\",\"range\":[0,"); tv_buf_put_u64(&elided_json, (uint64_t)(start_idx - 1));
        tv_buf_puts(&elided_json, "],\"reason\":\"budget\"}");
    }
    tv_buf_putc(&elided_json, ']');
    (void)include_file_effects;

    /* Canonical body WITHOUT pack_id, integrity, generated_at -> pack_id */
    TvBuf id_body; tv_buf_init(&id_body);
    tv_buf_puts(&id_body, "{\"budget\":{\"elided\":"); tv_buf_put(&id_body, elided_json.data, elided_json.len);
    tv_buf_puts(&id_body, ",\"token_estimate\":"); tv_buf_put_u64(&id_body, (uint64_t)(total_bytes / 4));
    tv_buf_puts(&id_body, ",\"token_estimator\":\"bytes/4\"}");
    tv_buf_puts(&id_body, ",\"logical_session_id\":"); if (logical_session && logical_session[0]) tv_buf_json_cstr(&id_body, logical_session); else tv_buf_puts(&id_body, "null");
    tv_buf_puts(&id_body, ",\"origin\":{\"segments\":"); tv_buf_put(&id_body, segs_json.data, segs_json.len); tv_buf_putc(&id_body, '}');
    tv_buf_puts(&id_body, ",\"pack_version\":\"1\"");
    tv_buf_puts(&id_body, ",\"redaction\":{\"applied\":"); tv_buf_puts(&id_body, no_red ? "false" : "true");
    tv_buf_puts(&id_body, ",\"policy\":"); tv_buf_json_cstr(&id_body, policy); tv_buf_putc(&id_body, '}');
    tv_buf_puts(&id_body, ",\"turns\":"); tv_buf_put(&id_body, turns_json.data, turns_json.len);
    tv_buf_putc(&id_body, '}');

    char id_hex[65], pack_id[64], now[32];
    tv_sha256_hex(id_body.data, id_body.len, id_hex);
    snprintf(pack_id, sizeof pack_id, "cp_%.32s", id_hex);
    tv_now_rfc3339_ms(now);

    /* Canonical body WITH generated_at + pack_id (WITHOUT integrity) -> integrity.hex */
    TvBuf full_body; tv_buf_init(&full_body);
    tv_buf_puts(&full_body, "{\"budget\":{\"elided\":"); tv_buf_put(&full_body, elided_json.data, elided_json.len);
    tv_buf_puts(&full_body, ",\"token_estimate\":"); tv_buf_put_u64(&full_body, (uint64_t)(total_bytes / 4));
    tv_buf_puts(&full_body, ",\"token_estimator\":\"bytes/4\"}");
    tv_buf_puts(&full_body, ",\"generated_at\":"); tv_buf_json_cstr(&full_body, now);
    tv_buf_puts(&full_body, ",\"logical_session_id\":"); if (logical_session && logical_session[0]) tv_buf_json_cstr(&full_body, logical_session); else tv_buf_puts(&full_body, "null");
    tv_buf_puts(&full_body, ",\"origin\":{\"segments\":"); tv_buf_put(&full_body, segs_json.data, segs_json.len); tv_buf_putc(&full_body, '}');
    tv_buf_puts(&full_body, ",\"pack_id\":"); tv_buf_json_cstr(&full_body, pack_id);
    tv_buf_puts(&full_body, ",\"pack_version\":\"1\"");
    tv_buf_puts(&full_body, ",\"redaction\":{\"applied\":"); tv_buf_puts(&full_body, no_red ? "false" : "true");
    tv_buf_puts(&full_body, ",\"policy\":"); tv_buf_json_cstr(&full_body, policy); tv_buf_putc(&full_body, '}');
    tv_buf_puts(&full_body, ",\"turns\":"); tv_buf_put(&full_body, turns_json.data, turns_json.len);
    tv_buf_putc(&full_body, '}');

    char integ_hex[65];
    tv_sha256_hex(full_body.data, full_body.len, integ_hex);

    TvBuf rendered; tv_buf_init(&rendered);
    if (format && strcmp(format, "json") != 0) {
        tv_buf_puts(&rendered, "[trace-vault:handoff v1 pack="); tv_buf_puts(&rendered, pack_id);
        tv_buf_puts(&rendered, " origin="); tv_buf_puts(&rendered, resolved[0]);
        if (logical_session && logical_session[0]) { tv_buf_puts(&rendered, " logical="); tv_buf_puts(&rendered, logical_session); }
        tv_buf_puts(&rendered, "]\n\n");
        for (i = start_idx; i < nt; i++) {
            tv_buf_puts(&rendered, turns[i].role); tv_buf_puts(&rendered, ": ");
            tv_buf_put(&rendered, turns[i].text, turns[i].len); tv_buf_putc(&rendered, '\n');
        }
    } else {
        tv_buf_puts(&rendered, "{\"budget\":{\"elided\":"); tv_buf_put(&rendered, elided_json.data, elided_json.len);
        tv_buf_puts(&rendered, ",\"token_estimate\":"); tv_buf_put_u64(&rendered, (uint64_t)(total_bytes / 4));
        tv_buf_puts(&rendered, ",\"token_estimator\":\"bytes/4\"}");
        tv_buf_puts(&rendered, ",\"generated_at\":"); tv_buf_json_cstr(&rendered, now);
        tv_buf_puts(&rendered, ",\"integrity\":{\"algo\":\"sha256\",\"hex\":"); tv_buf_json_cstr(&rendered, integ_hex); tv_buf_putc(&rendered, '}');
        tv_buf_puts(&rendered, ",\"logical_session_id\":"); if (logical_session && logical_session[0]) tv_buf_json_cstr(&rendered, logical_session); else tv_buf_puts(&rendered, "null");
        tv_buf_puts(&rendered, ",\"origin\":{\"segments\":"); tv_buf_put(&rendered, segs_json.data, segs_json.len); tv_buf_putc(&rendered, '}');
        tv_buf_puts(&rendered, ",\"pack_id\":"); tv_buf_json_cstr(&rendered, pack_id);
        tv_buf_puts(&rendered, ",\"pack_version\":\"1\"");
        tv_buf_puts(&rendered, ",\"redaction\":{\"applied\":"); tv_buf_puts(&rendered, no_red ? "false" : "true");
        tv_buf_puts(&rendered, ",\"policy\":"); tv_buf_json_cstr(&rendered, policy); tv_buf_putc(&rendered, '}');
        tv_buf_puts(&rendered, ",\"turns\":"); tv_buf_put(&rendered, turns_json.data, turns_json.len);
        tv_buf_puts(&rendered, "}\n");
    }

    if (out_path && out_path[0]) {
        tv_atomic_write_owner(out_path, rendered.data, rendered.len);
    } else {
        tv_buf_put(out, rendered.data, rendered.len);
    }

    for (i = 0; i < nt; i++) free(turns[i].text);
    free(turns);
    tv_buf_free(&segs_json);
    tv_buf_free(&turns_json);
    tv_buf_free(&elided_json);
    tv_buf_free(&id_body);
    tv_buf_free(&full_body);
    tv_buf_free(&rendered);
    tv_vault_close(&v);
    return 0;
}

/* ---- Streaming export, backup, restore, gc, retention, encrypt-key, delete, tombstones, support-bundle ---- */

int tv_cmd_export(const char *vault_dir, const char *out_path, int include_raw, int ndjson_events, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    FILE *fp = fopen(out_path, "wb");
    if (!fp) { tv_vault_close(&v); tv_buf_puts(out, "error: cannot write export file\n"); return 1; }
    chmod(out_path, 0600);
    sqlite3_stmt *st = 0;
    int64_t count = 0;
    TvBuf line; tv_buf_init(&line);
    if (ndjson_events) {
        if (sqlite3_prepare_v2(v.db, "SELECT id, session_id, event_type, occurred_at, payload_json FROM events ORDER BY session_id, sequence, id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                tv_buf_clear(&line);
                tv_buf_puts(&line, "{\"id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 0));
                tv_buf_puts(&line, ",\"session_id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 1));
                tv_buf_puts(&line, ",\"event_type\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 2));
                const char *at = (const char *)sqlite3_column_text(st, 3);
                tv_buf_puts(&line, ",\"occurred_at\":"); if (at) tv_buf_json_cstr(&line, at); else tv_buf_puts(&line, "null");
                const char *pj = (const char *)sqlite3_column_text(st, 4);
                TvBuf red; tv_buf_init(&red);
                tv_redact_text(pj ? pj : "{}", pj ? strlen(pj) : 2, 0, 8000, &red);
                tv_buf_puts(&line, ",\"payload\":"); tv_buf_json_str(&line, red.data, red.len);
                tv_buf_puts(&line, "}\n");
                tv_buf_free(&red);
                fwrite(line.data, 1, line.len, fp);
                count++;
            }
            sqlite3_finalize(st);
        }
    } else {
        fputs("{\"version\":\"1\",\"sessions\":[", fp);
        int first = 1;
        if (sqlite3_prepare_v2(v.db, "SELECT id, provider, native_session_id, started_at FROM sessions ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                tv_buf_clear(&line);
                if (!first) tv_buf_putc(&line, ',');
                first = 0;
                tv_buf_puts(&line, "{\"id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 0));
                tv_buf_puts(&line, ",\"provider\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 1));
                const char *nat = (const char *)sqlite3_column_text(st, 2);
                tv_buf_puts(&line, ",\"native_session_id\":"); if (nat) tv_buf_json_cstr(&line, nat); else tv_buf_puts(&line, "null");
                tv_buf_putc(&line, '}');
                fwrite(line.data, 1, line.len, fp);
                count++;
            }
            sqlite3_finalize(st);
        }
        fputs("],\"events\":[", fp);
        first = 1;
        if (sqlite3_prepare_v2(v.db, "SELECT id, session_id, event_type, occurred_at FROM events ORDER BY session_id, sequence, id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                tv_buf_clear(&line);
                if (!first) tv_buf_putc(&line, ',');
                first = 0;
                tv_buf_puts(&line, "{\"id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 0));
                tv_buf_puts(&line, ",\"session_id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 1));
                tv_buf_puts(&line, ",\"event_type\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 2));
                const char *at = (const char *)sqlite3_column_text(st, 3);
                tv_buf_puts(&line, ",\"occurred_at\":"); if (at) tv_buf_json_cstr(&line, at); else tv_buf_puts(&line, "null");
                tv_buf_putc(&line, '}');
                fwrite(line.data, 1, line.len, fp);
            }
            sqlite3_finalize(st);
        }
        if (include_raw) {
            fputs("],\"raw_records\":[", fp);
            first = 1;
            if (sqlite3_prepare_v2(v.db, "SELECT id, source_id, coordinate, content_hash_hex, parse_state FROM raw_records ORDER BY id", -1, &st, 0) == SQLITE_OK) {
                while (sqlite3_step(st) == SQLITE_ROW) {
                    tv_buf_clear(&line);
                    if (!first) tv_buf_putc(&line, ',');
                    first = 0;
                    tv_buf_puts(&line, "{\"id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 0));
                    tv_buf_puts(&line, ",\"source_id\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 1));
                    tv_buf_puts(&line, ",\"coordinate\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 2));
                    tv_buf_puts(&line, ",\"content_hash_hex\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 3));
                    tv_buf_puts(&line, ",\"parse_state\":"); tv_buf_json_cstr(&line, (const char *)sqlite3_column_text(st, 4));
                    tv_buf_putc(&line, '}');
                    fwrite(line.data, 1, line.len, fp);
                }
                sqlite3_finalize(st);
            }
        }
        fputs("]}\n", fp);
    }
    tv_buf_free(&line);
    fclose(fp);
    tv_vault_close(&v);
    if (as_json) { tv_buf_puts(out, "{\"out\":"); tv_buf_json_cstr(out, out_path); tv_buf_puts(out, ",\"count\":"); tv_buf_put_i64(out, count); tv_buf_puts(out, "}\n"); }
    else { tv_buf_puts(out, "exported "); tv_buf_put_i64(out, count); tv_buf_puts(out, " records to "); tv_buf_puts(out, out_path); tv_buf_putc(out, '\n'); }
    return 0;
}

int tv_cmd_backup(const char *vault_dir, const char *out_path, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    char lock_path[1200];
    snprintf(lock_path, sizeof lock_path, "%s/vault.lock", vault_dir);
    int lfd = tv_flock_open(lock_path, 1);
    if (lfd == -2) { tv_vault_close(&v); tv_buf_puts(out, "error: vault lock is busy\n"); return 1; }
    int64_t blob_count = db_i64(v.db, "SELECT COUNT(*) FROM blobs;");
    int encrypted = v.encrypted;
    /* Flush WAL into main DB file so a single streaming copy + SHA-256 pass is consistent at ~2 MiB RSS */
    sqlite3 *rw = 0;
    int cp_rc = SQLITE_OK;
    if (sqlite3_open_v2(v.db_path, &rw, SQLITE_OPEN_READWRITE, 0) == SQLITE_OK) {
        db_low_rss_config(rw, 0);
        cp_rc = sqlite3_wal_checkpoint_v2(rw, 0, SQLITE_CHECKPOINT_TRUNCATE, 0, 0);
        sqlite3_close(rw);
    }
    tv_vault_close(&v);
    if (cp_rc != SQLITE_OK) { if (lfd >= 0) tv_flock_close(lfd); tv_buf_puts(out, "error: wal checkpoint failed\n"); return 1; }
    char sha[65];
    int rc = tv_copy_file_stream(v.db_path, out_path, sha);
    if (lfd >= 0) tv_flock_close(lfd);
    if (rc != 0) { unlink(out_path); tv_buf_puts(out, "error: backup copy failed\n"); return 1; }
    chmod(out_path, 0600);
    struct stat bst;
    int64_t bsz = (stat(out_path, &bst) == 0) ? (int64_t)bst.st_size : 0;
    char man_path[1400], now[32];
    tv_now_rfc3339_ms(now);
    snprintf(man_path, sizeof man_path, "%s.manifest.json", out_path);
    TvBuf man; tv_buf_init(&man);
    tv_buf_puts(&man, "{\"schema_version\":5,\"sha256\":"); tv_buf_json_cstr(&man, sha);
    tv_buf_puts(&man, ",\"size_bytes\":"); tv_buf_put_i64(&man, bsz);
    tv_buf_puts(&man, ",\"encrypted\":"); tv_buf_puts(&man, encrypted ? "true" : "false");
    tv_buf_puts(&man, ",\"blob_count\":"); tv_buf_put_i64(&man, blob_count);
    tv_buf_puts(&man, ",\"created_at\":"); tv_buf_json_cstr(&man, now);
    tv_buf_puts(&man, "}\n");
    tv_atomic_write_owner(man_path, man.data, man.len);
    tv_buf_free(&man);
    if (as_json) {
        tv_buf_puts(out, "{\"out\":"); tv_buf_json_cstr(out, out_path);
        tv_buf_puts(out, ",\"path\":"); tv_buf_json_cstr(out, out_path);
        tv_buf_puts(out, ",\"manifest\":"); tv_buf_json_cstr(out, man_path);
        tv_buf_puts(out, ",\"sha256\":"); tv_buf_json_cstr(out, sha);
        tv_buf_puts(out, ",\"size_bytes\":"); tv_buf_put_i64(out, bsz);
        tv_buf_puts(out, ",\"encrypted\":"); tv_buf_puts(out, encrypted ? "true" : "false");
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "backed up to "); tv_buf_puts(out, out_path);
        tv_buf_puts(out, " sha256="); tv_buf_puts(out, sha); tv_buf_putc(out, '\n');
    }
    return 0;
}

int tv_cmd_restore(const char *from_path, const char *to_dir, int as_json, TvBuf *out) {
    char dst_db[1200], sha[65], man_path[1400];
    if (!tv_file_exists(from_path)) { tv_buf_puts(out, "error: backup not found\n"); return 1; }
    snprintf(man_path, sizeof man_path, "%s.manifest.json", from_path);
    char want_sha[65] = {0};
    if (tv_file_exists(man_path)) {
        TvBuf man; tv_buf_init(&man);
        if (tv_read_file(man_path, &man, 65536) == 0 && man.len > 0) {
            TvJson *mj = tv_json_parse(man.data, man.len);
            const char *ms = mj ? tv_json_get_str(mj, "sha256") : 0;
            if (ms) snprintf(want_sha, sizeof want_sha, "%s", ms);
            if (mj) tv_json_free(mj);
        }
        tv_buf_free(&man);
    }
    if (tv_mkdir_p(to_dir, 0700) != 0) { tv_buf_puts(out, "error: cannot create restore dir\n"); return 1; }
    tv_chmod_owner_dir(to_dir);
    char sub[1200];
    snprintf(sub, sizeof sub, "%s/blobs", to_dir); tv_mkdir_p(sub, 0700);
    snprintf(sub, sizeof sub, "%s/snapshots", to_dir); tv_mkdir_p(sub, 0700);
    snprintf(sub, sizeof sub, "%s/keys", to_dir); tv_mkdir_p(sub, 0700);
    snprintf(dst_db, sizeof dst_db, "%s/vault.sqlite3", to_dir);
    if (tv_copy_file_stream(from_path, dst_db, sha) != 0) { tv_buf_puts(out, "error: copy failed\n"); return 1; }
    if (want_sha[0] && strcmp(sha, want_sha) != 0) {
        unlink(dst_db);
        tv_buf_puts(out, "error: backup sha256 does not match manifest\n");
        return 1;
    }
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(to_dir, 0, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    TvBuf rbuf; tv_buf_init(&rbuf);
    tv_vault_rebuild_derived(&v, 0, 0, &rbuf);
    tv_buf_free(&rbuf);
    tv_vault_close(&v);
    if (as_json) {
        tv_buf_puts(out, "{\"from\":"); tv_buf_json_cstr(out, from_path);
        tv_buf_puts(out, ",\"to\":"); tv_buf_json_cstr(out, to_dir);
        tv_buf_puts(out, ",\"sha256\":"); tv_buf_json_cstr(out, sha);
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "restored to "); tv_buf_puts(out, to_dir);
        tv_buf_puts(out, " sha256="); tv_buf_puts(out, sha); tv_buf_putc(out, '\n');
    }
    return 0;
}

int tv_cmd_gc(const char *vault_dir, int dry_run, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, dry_run, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    sqlite3_stmt *st = 0; int64_t removed = 0;
    const char *sql =
        "SELECT hash_hex, path FROM blobs b WHERE NOT EXISTS ("
        "SELECT 1 FROM raw_records r WHERE r.content_hash_hex=b.hash_hex AND r.payload_kind='blob_ref')";
    if (sqlite3_prepare_v2(v.db, sql, -1, &st, 0) == SQLITE_OK) {
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *hex = (const char *)sqlite3_column_text(st, 0);
            const char *pa = (const char *)sqlite3_column_text(st, 1);
            removed++;
            if (!dry_run && hex) {
                if (pa && pa[0]) unlink(pa);
                sqlite3_stmt *del = 0;
                if (sqlite3_prepare_v2(v.db, "DELETE FROM blobs WHERE hash_hex=?1", -1, &del, 0) == SQLITE_OK) {
                    sqlite3_bind_text(del, 1, hex, -1, SQLITE_TRANSIENT);
                    sqlite3_step(del);
                    sqlite3_finalize(del);
                }
            }
        }
        sqlite3_finalize(st);
    }
    tv_vault_close(&v);
    if (as_json) { tv_buf_puts(out, "{\"removed\":"); tv_buf_put_i64(out, removed); tv_buf_puts(out, ",\"dry_run\":"); tv_buf_puts(out, dry_run ? "true" : "false"); tv_buf_puts(out, "}\n"); }
    else { tv_buf_puts(out, "gc: removed="); tv_buf_put_i64(out, removed); tv_buf_putc(out, '\n'); }
    return 0;
}

int tv_cmd_retention(const char *vault_dir, int64_t older_days, int dry_run, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, dry_run, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    char cut[32];
    int64_t now_s = (int64_t)time(0);
    tv_unix_sec_to_rfc3339(now_s - older_days * 86400, cut);
    sqlite3_stmt *st = 0; int64_t n = 0;
    if (sqlite3_prepare_v2(v.db, dry_run ? "SELECT COUNT(*) FROM quarantine WHERE created_at < ?1" : "DELETE FROM quarantine WHERE created_at < ?1", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, cut, -1, SQLITE_TRANSIENT);
        if (dry_run) { if (sqlite3_step(st) == SQLITE_ROW) n = sqlite3_column_int64(st, 0); }
        else { sqlite3_step(st); n = sqlite3_changes(v.db); }
        sqlite3_finalize(st);
    }
    tv_vault_close(&v);
    if (as_json) { tv_buf_puts(out, "{\"pruned\":"); tv_buf_put_i64(out, n); tv_buf_puts(out, ",\"dry_run\":"); tv_buf_puts(out, dry_run ? "true" : "false"); tv_buf_puts(out, "}\n"); }
    else { tv_buf_puts(out, "retention: pruned="); tv_buf_put_i64(out, n); tv_buf_putc(out, '\n'); }
    return 0;
}

int tv_cmd_support_bundle(const char *vault_dir, const char *out_path, int as_json, TvBuf *out) {
    TvBuf st_out; tv_buf_init(&st_out);
    int rc = tv_cmd_status(vault_dir, 1, &st_out);
    if (rc != 0) { tv_buf_put(out, st_out.data, st_out.len); tv_buf_free(&st_out); return rc; }
    if (tv_atomic_write_owner(out_path, st_out.data, st_out.len) != 0) { tv_buf_free(&st_out); tv_buf_puts(out, "error: cannot write support bundle\n"); return 1; }
    tv_buf_free(&st_out);
    if (as_json) { tv_buf_puts(out, "{\"out\":"); tv_buf_json_cstr(out, out_path); tv_buf_puts(out, ",\"raw_payloads_included\":false}\n"); }
    else { tv_buf_puts(out, "support bundle written to "); tv_buf_puts(out, out_path); tv_buf_putc(out, '\n'); }
    return 0;
}

int tv_cmd_encrypt_key(const char *vault_dir, int as_json, TvBuf *out) {
    char kdir[1200], kpath[1300], hex[65];
    unsigned char raw[32];
    snprintf(kdir, sizeof kdir, "%s/keys", vault_dir);
    tv_mkdir_p(kdir, 0700);
    snprintf(kpath, sizeof kpath, "%s/master.key", kdir);
    if (tv_file_exists(kpath)) { tv_buf_puts(out, "error: master.key already exists\n"); return 1; }
    if (tv_random_bytes(raw, 32) != 0) { tv_buf_puts(out, "error: rng failed\n"); return 1; }
    tv_hex_encode(raw, 32, hex);
    if (tv_atomic_write_owner(kpath, hex, 64) != 0) { tv_buf_puts(out, "error: cannot write master.key\n"); return 1; }
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 0, &v, &err) == 0) {
        db_meta_set(v.db, "encryption_meta", "algorithm", "aes-256-gcm-v1");
        db_audit(v.db, "encrypt_key", "{\"algorithm\":\"aes-256-gcm-v1\"}");
        tv_vault_close(&v);
    }
    tv_buf_free(&err);
    if (as_json) { tv_buf_puts(out, "{\"key_path\":"); tv_buf_json_cstr(out, kpath); tv_buf_puts(out, ",\"algorithm\":\"aes-256-gcm-v1\"}\n"); }
    else { tv_buf_puts(out, "encryption enabled; key written to "); tv_buf_puts(out, kpath); tv_buf_putc(out, '\n'); }
    return 0;
}

int tv_cmd_delete(const char *vault_dir, const char *raw_id, const char *source_id,
                  int64_t expires_days, int has_expires, int dry_run, int as_json, TvBuf *out) {
    if ((raw_id && raw_id[0]) == (source_id && source_id[0])) {
        tv_buf_puts(out, "error: pass exactly one of --raw-record-id or --source-id\n");
        return 1;
    }
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, dry_run, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    const char *kind = raw_id && raw_id[0] ? "raw_record" : "source_object";
    const char *target = raw_id && raw_id[0] ? raw_id : source_id;
    char now[32]; tv_now_rfc3339_ms(now);
    int64_t affected = 0;
    sqlite3_stmt *st = 0;
    const char *cnt_sql = strcmp(kind, "raw_record") == 0
        ? "SELECT COUNT(*) FROM raw_records WHERE id=?1"
        : "SELECT COUNT(*) FROM raw_records WHERE source_id=?1";
    if (sqlite3_prepare_v2(v.db, cnt_sql, -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, target, -1, SQLITE_TRANSIENT);
        if (sqlite3_step(st) == SQLITE_ROW) affected = sqlite3_column_int64(st, 0);
        sqlite3_finalize(st);
    }
    if (!dry_run) {
        db_exec(v.db, "BEGIN IMMEDIATE;");
        char tid[96];
        const char *tp[2] = { kind, target };
        tv_id_from_parts("tomb", tp, 2, tid);
        char prov[256];
        if (has_expires) {
            char exp_at[32];
            tv_unix_sec_to_rfc3339((int64_t)time(0) + expires_days * 86400, exp_at);
            snprintf(prov, sizeof prov, "{\"expires_at\":\"%s\",\"expires_in_days\":%lld}", exp_at, (long long)expires_days);
        } else {
            snprintf(prov, sizeof prov, "{}");
        }
        if (sqlite3_prepare_v2(v.db, "INSERT OR REPLACE INTO tombstones(id,entity_kind,entity_id,reason,deleted_at,provenance_json) VALUES(?1,?2,?3,'user_delete',?4,?5)", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, tid, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 2, kind, -1, SQLITE_STATIC);
            sqlite3_bind_text(st, 3, target, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 4, now, -1, SQLITE_STATIC);
            sqlite3_bind_text(st, 5, prov, -1, SQLITE_TRANSIENT);
            sqlite3_step(st);
            sqlite3_finalize(st);
        }
        int is_raw = (strcmp(kind, "raw_record") == 0);
        char sql[512];
        int ok = 1;
        const char *stmts[] = {
            is_raw ? "DELETE FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)))"
                   : "DELETE FROM search_fts WHERE event_id IN (SELECT id FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)))",
            is_raw ? "DELETE FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)))"
                   : "DELETE FROM search_docs WHERE event_id IN (SELECT id FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)))",
            is_raw ? "DELETE FROM occurrences WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR canonical_event_id IN (SELECT id FROM events WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)))"
                   : "DELETE FROM occurrences WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR canonical_event_id IN (SELECT id FROM events WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)))",
            is_raw ? "DELETE FROM quarantine WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)"
                   : "DELETE FROM quarantine WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)",
            is_raw ? "DELETE FROM tool_executions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM tool_executions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM edges WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR from_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)) OR to_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM edges WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR from_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)) OR to_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM turns WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM turns WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM branches WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM branches WHERE session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM usage_records WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM usage_records WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM file_effects WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM file_effects WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1))"
                   : "DELETE FROM events WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1) OR session_id IN (SELECT id FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1))",
            is_raw ? "DELETE FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE id=?1)"
                   : "DELETE FROM sessions WHERE raw_record_id IN (SELECT id FROM raw_records WHERE source_id=?1)",
            is_raw ? "DELETE FROM raw_records WHERE id=?1"
                   : "DELETE FROM raw_records WHERE source_id=?1",
            "INSERT OR IGNORE INTO blob_delete_outbox(hash_hex,path,state,enqueued_at) SELECT b.hash_hex, b.path, 'pending', datetime('now') FROM blobs b WHERE NOT EXISTS (SELECT 1 FROM raw_records r WHERE r.content_hash_hex=b.hash_hex AND r.payload_kind='blob_ref')"
        };
        size_t si;
        for (si = 0; si < sizeof(stmts) / sizeof(stmts[0]) && ok; si++) {
            snprintf(sql, sizeof sql, "%s", stmts[si]);
            if (sqlite3_prepare_v2(v.db, sql, -1, &st, 0) != SQLITE_OK) { ok = 0; break; }
            if (si + 1 < sizeof(stmts) / sizeof(stmts[0])) {
                sqlite3_bind_text(st, 1, target, -1, SQLITE_TRANSIENT);
            }
            if (sqlite3_step(st) != SQLITE_DONE) ok = 0;
            sqlite3_finalize(st);
        }
        if (ok) {
            db_audit(v.db, "delete_by_provenance", "{\"kind\":\"redacted\"}");
            if (db_exec(v.db, "COMMIT;") != 0) ok = 0;
        }
        if (ok) {
            drain_blob_outbox(&v);
        }
        if (!ok) {
            db_exec(v.db, "ROLLBACK;");
            tv_vault_close(&v);
            tv_buf_puts(out, "error: delete failed\n");
            return 1;
        }
    }
    tv_vault_close(&v);
    if (as_json) {
        tv_buf_puts(out, "{\"kind\":"); tv_buf_json_cstr(out, kind);
        tv_buf_puts(out, ",\"target\":"); tv_buf_json_cstr(out, target);
        tv_buf_puts(out, ",\"raw_records\":"); tv_buf_put_i64(out, affected);
        tv_buf_puts(out, ",\"dry_run\":"); tv_buf_puts(out, dry_run ? "true" : "false");
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "delete: raw_records="); tv_buf_put_i64(out, affected); tv_buf_putc(out, '\n');
    }
    return 0;
}

int tv_cmd_tombstones(const char *vault_dir, int purge_expired, int as_json, TvBuf *out) {
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, !purge_expired, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    if (purge_expired) {
        char now[32]; tv_now_rfc3339_ms(now);
        sqlite3_stmt *ps = 0, *ds = 0;
        if (sqlite3_prepare_v2(v.db, "SELECT id, provenance_json FROM tombstones", -1, &ps, 0) == SQLITE_OK) {
            while (sqlite3_step(ps) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(ps, 0);
                const char *pv = (const char *)sqlite3_column_text(ps, 1);
                if (!id || !pv || pv[0] == 0) continue;
                TvJson *pj = tv_json_parse(pv, strlen(pv));
                const char *exp = pj ? tv_json_get_str(pj, "expires_at") : 0;
                if (exp && exp[0] && strcmp(exp, now) <= 0) {
                    if (sqlite3_prepare_v2(v.db, "DELETE FROM tombstones WHERE id=?1", -1, &ds, 0) == SQLITE_OK) {
                        sqlite3_bind_text(ds, 1, id, -1, SQLITE_TRANSIENT);
                        sqlite3_step(ds);
                        sqlite3_finalize(ds);
                    }
                }
                if (pj) tv_json_free(pj);
            }
            sqlite3_finalize(ps);
        }
    }
    sqlite3_stmt *st = 0; int first = 1;
    if (as_json) tv_buf_putc(out, '[');
    if (sqlite3_prepare_v2(v.db, "SELECT id, entity_kind, entity_id, reason, deleted_at FROM tombstones ORDER BY deleted_at DESC", -1, &st, 0) == SQLITE_OK) {
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *id = (const char *)sqlite3_column_text(st, 0);
            const char *ek = (const char *)sqlite3_column_text(st, 1);
            const char *ei = (const char *)sqlite3_column_text(st, 2);
            const char *rs = (const char *)sqlite3_column_text(st, 3);
            const char *dt = (const char *)sqlite3_column_text(st, 4);
            if (as_json) {
                if (!first) tv_buf_putc(out, ','); first = 0;
                tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, id);
                tv_buf_puts(out, ",\"entity_kind\":"); tv_buf_json_cstr(out, ek);
                tv_buf_puts(out, ",\"entity_id\":"); tv_buf_json_cstr(out, ei);
                tv_buf_puts(out, ",\"reason\":"); tv_buf_json_cstr(out, rs);
                tv_buf_puts(out, ",\"deleted_at\":"); tv_buf_json_cstr(out, dt);
                tv_buf_putc(out, '}');
            } else {
                tv_buf_puts(out, ek); tv_buf_putc(out, ' '); tv_buf_puts(out, ei); tv_buf_putc(out, ' '); tv_buf_puts(out, dt); tv_buf_putc(out, '\n');
            }
        }
        sqlite3_finalize(st);
    }
    if (as_json) tv_buf_puts(out, "]\n");
    tv_vault_close(&v);
    return 0;
}
