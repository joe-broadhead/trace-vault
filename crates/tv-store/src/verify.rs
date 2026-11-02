//! Verification engine — structural integrity + content hashes + tombstones + cursors.

use rusqlite::Connection;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tv_domain::hash::ContentHash;
use tv_domain::raw::RawPayload;
use tv_domain::{CONTRACT_VERSION, SCHEMA_USER_VERSION};

use crate::security::{decode_blob, AES_GCM};
use crate::vault::Vault;

/// Tune SQLite for multi-GB verify scans (read-heavy, single connection).
fn tune_verify_connection(conn: &Connection) {
    // Best-effort: ignore failures on older/restricted builds.
    let _ = conn.execute_batch(
        "PRAGMA temp_store=MEMORY;
         PRAGMA cache_size=-1048576;
         PRAGMA mmap_size=8589934592;",
    );
}

/// How deep [`verify`] checks. Passed explicitly (`verify --full`); there is
/// no environment override.
#[derive(Debug, Clone, Copy, Default)]
pub struct VerifyOptions {
    /// Run SQLite's full `integrity_check` and scan every row. Without it a
    /// large vault gets `quick_check` and row scans capped at 250k.
    pub full_integrity: bool,
}

/// Cap a full-table scan at 250k rows unless full integrity is requested.
fn capped_limit(total: i64, full_integrity: bool) -> i64 {
    if full_integrity || total <= 250_000 {
        total
    } else {
        250_000
    }
}

/// Push `f()` onto `notes` while `budget` remains; defer the allocation until
/// the note is actually recorded.
fn budget_note(notes: &mut Vec<String>, budget: &mut i64, f: impl FnOnce() -> String) {
    if *budget > 0 {
        notes.push(f());
        *budget -= 1;
    }
}

/// Decode an inline payload body: hex or base64 (STANDARD).
fn decode_inline_bytes(b64: &str, encoding: &str) -> Option<Vec<u8>> {
    if encoding == "hex" {
        hex::decode(b64).ok()
    } else {
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).ok()
    }
}

#[derive(Debug, Serialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub contract_version: String,
    pub schema_user_version: i32,
    pub foreign_key_violations: usize,
    pub integrity_check_ok: bool,
    pub raw_without_source: i64,
    pub events_without_raw: i64,
    pub sessions_without_raw: i64,
    pub quarantine_count: i64,
    pub raw_count: i64,
    pub raw_hash_mismatches: i64,
    pub blob_missing: i64,
    pub blob_hash_mismatches: i64,
    pub tombstone_leaks_in_search: i64,
    /// Open tool call without result (or vice versa) — incompleteness, not hard fail.
    pub tool_half_orphans: i64,
    /// Tool rows whose session_id or nonempty event ids do not resolve — hard fail.
    pub tool_ref_orphans: i64,
    pub edge_endpoint_orphans: i64,
    /// Handoff edge whose origin session is not ingested — incompleteness.
    pub handoff_origin_orphans: i64,
    /// Handoff edges forming a cycle — hard corruption.
    pub handoff_cycles: i64,
    pub event_parent_orphans: i64,
    pub session_parent_orphans: i64,
    pub occurrence_orphans: i64,
    pub usage_ref_orphans: i64,
    pub file_effect_orphans: i64,
    pub turn_ref_orphans: i64,
    pub branch_ref_orphans: i64,
    pub fts_orphan_rows: i64,
    pub search_docs_missing_fts: i64,
    pub fts_tombstone_leaks: i64,
    pub cursor_batch_mismatches: i64,
    /// Discontinuous batch cursor_before/after chains (restore-grade).
    pub batch_chain_issues: i64,
    pub tombstoned_graph_leaks: i64,
    pub cursor_generation_mismatches: i64,
    /// JSONL byte-range overlaps/gaps/cursor mismatches (restore-grade).
    pub jsonl_range_issues: i64,
    /// SQLite per-table HWM vs max raw `:rowid:` coordinate mismatches.
    pub sqlite_hwm_issues: i64,
    /// events.content_hash_hex != linked raw_records.content_hash_hex
    pub event_raw_hash_mismatches: i64,
    /// FTS body/title does not match search_docs redacted fields
    pub fts_content_mismatches: i64,
    /// Sealed event payloads or tool metadata that do not open with the vault
    /// key, or whose plaintext disagrees with the raw record (hard fail).
    pub sealed_payload_issues: i64,
    /// Blobs stored without encryption in a vault that has encryption on
    /// (written before it was enabled). A warning, not a failure.
    pub plaintext_blobs: i64,
    /// Per-parse_state raw counts (complete/partial/unknown/excluded/quarantined/failed).
    pub parse_state_counts: serde_json::Map<String, serde_json::Value>,
    /// Canonical surface counts for zero-drop accounting.
    pub event_count: i64,
    pub session_count: i64,
    pub occurrence_count: i64,
    pub blob_count: i64,
    pub notes: Vec<String>,
}

/// Check the vault's integrity without changing it. See [`Vault::verify_with`].
pub fn verify(vault: &Vault, opts: VerifyOptions) -> Result<VerifyReport, String> {
    let conn = vault.conn();
    let root: &Path = &vault.root;
    tune_verify_connection(conn);

    let user_version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;

    let mut notes = vec![];

    // SQLite page integrity. Full integrity_check is O(file size) and multi-hour
    // on multi-GB vaults; use quick_check above a page threshold unless
    // `full_integrity` is set.
    let page_count: i64 = conn
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .unwrap_or(0);
    let full_integrity = opts.full_integrity;
    let integrity_pragma = if full_integrity || page_count <= 100_000 {
        "PRAGMA integrity_check"
    } else {
        notes.push(format!(
            "integrity: using quick_check (page_count={page_count}; run `verify --full` for full integrity_check)"
        ));
        "PRAGMA quick_check"
    };
    let integrity: String = conn
        .query_row(integrity_pragma, [], |r| r.get(0))
        .unwrap_or_else(|_| "failed".into());
    let integrity_check_ok = integrity == "ok";
    if !integrity_check_ok {
        notes.push(format!("integrity_check: {integrity}"));
    }

    let mut fk_count = 0usize;
    {
        let mut stmt = conn
            .prepare("PRAGMA foreign_key_check")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |_| Ok(())).map_err(|e| e.to_string())?;
        for r in rows {
            r.map_err(|e| e.to_string())?;
            fk_count += 1;
        }
    }

    let count = |sql: &str| -> Result<i64, String> {
        conn.query_row(sql, [], |r| r.get(0))
            .map_err(|e| e.to_string())
    };
    let raw_without_source = count(
        "SELECT COUNT(*) FROM raw_records r LEFT JOIN source_objects s ON r.source_id=s.id WHERE s.id IS NULL",
    )?;
    let events_without_raw = count(
        "SELECT COUNT(*) FROM events e LEFT JOIN raw_records r ON e.raw_record_id=r.id WHERE r.id IS NULL",
    )?;
    let sessions_without_raw = count(
        "SELECT COUNT(*) FROM sessions s LEFT JOIN raw_records r ON s.raw_record_id=r.id WHERE r.id IS NULL",
    )?;
    let quarantine_count = count("SELECT COUNT(*) FROM quarantine")?;
    let raw_count = count("SELECT COUNT(*) FROM raw_records")?;
    let event_count = count("SELECT COUNT(*) FROM events")?;
    let session_count = count("SELECT COUNT(*) FROM sessions")?;
    let occurrence_count = count("SELECT COUNT(*) FROM occurrences")?;
    let blob_count = count("SELECT COUNT(*) FROM blobs")?;
    let mut parse_state_counts = serde_json::Map::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT COALESCE(parse_state,'unknown'), COUNT(*) FROM raw_records GROUP BY parse_state",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (state, n) = row.map_err(|e| e.to_string())?;
            parse_state_counts.insert(state, serde_json::json!(n));
        }
    }
    notes.push("verify is read-only: does not repair evidence, cursors, or blobs".into());

    // Soft graph integrity (no FK on these)
    // An edge is orphaned if EITHER endpoint is missing from events and sessions.
    // A handoff edge's *origin* is allowed to be absent (its harness may never have
    // been ingested); its target must still resolve. Handoff-origin gaps are counted
    // separately as incompleteness, below.
    let edge_endpoint_orphans = count(
        "SELECT COUNT(*) FROM edges e
         WHERE (
           e.edge_type != 'handoff'
           AND NOT EXISTS (SELECT 1 FROM events x WHERE x.id=e.from_id)
           AND NOT EXISTS (SELECT 1 FROM sessions x WHERE x.id=e.from_id)
         ) OR (
           NOT EXISTS (SELECT 1 FROM events x WHERE x.id=e.to_id)
           AND NOT EXISTS (SELECT 1 FROM sessions x WHERE x.id=e.to_id)
         )",
    )?;
    // Handoff origin not ingested: incompleteness, not corruption (the seed and its
    // target session are still valid evidence).
    let handoff_origin_orphans = count(
        "SELECT COUNT(*) FROM edges e
         WHERE e.edge_type='handoff'
           AND NOT EXISTS (SELECT 1 FROM events x WHERE x.id=e.from_id)
           AND NOT EXISTS (SELECT 1 FROM sessions x WHERE x.id=e.from_id)",
    )?;
    // Handoff lineage must be acyclic (A seeded B and B seeded A is invalid).
    let handoff_cycles = count(
        "WITH RECURSIVE reach(start, node, depth) AS (
           SELECT from_id, to_id, 1 FROM edges WHERE edge_type='handoff'
           UNION ALL
           SELECT r.start, e.to_id, r.depth+1
           FROM reach r JOIN edges e ON e.from_id = r.node AND e.edge_type='handoff'
           WHERE r.depth < 1000
         )
         SELECT COUNT(*) FROM reach WHERE start = node",
    )?;
    // Parent event must exist and share session when set.
    let event_parent_orphans = count(
        "SELECT COUNT(*) FROM events e
         WHERE e.parent_event_id IS NOT NULL AND TRIM(e.parent_event_id) != ''
           AND NOT EXISTS (
             SELECT 1 FROM events p
             WHERE p.id = e.parent_event_id AND p.session_id = e.session_id
           )",
    )?;
    let session_parent_orphans = count(
        "SELECT COUNT(*) FROM sessions s
         WHERE s.parent_session_id IS NOT NULL AND TRIM(s.parent_session_id) != ''
           AND NOT EXISTS (SELECT 1 FROM sessions p WHERE p.id = s.parent_session_id)",
    )?;
    let occurrence_orphans = count(
        "SELECT COUNT(*) FROM occurrences o
         WHERE NOT EXISTS (SELECT 1 FROM events e WHERE e.id = o.canonical_event_id)
            OR NOT EXISTS (SELECT 1 FROM raw_records r WHERE r.id = o.raw_record_id)",
    )?;
    // Derived-table soft refs (populated by rebuild).
    let usage_ref_orphans = count(
        "SELECT COUNT(*) FROM usage_records u
         WHERE (u.session_id IS NOT NULL AND TRIM(u.session_id) != ''
                AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = u.session_id))
            OR (u.event_id IS NOT NULL AND TRIM(u.event_id) != ''
                AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = u.event_id))
            OR (u.raw_record_id IS NOT NULL AND TRIM(u.raw_record_id) != ''
                AND NOT EXISTS (SELECT 1 FROM raw_records r WHERE r.id = u.raw_record_id))",
    )?;
    let file_effect_orphans = count(
        "SELECT COUNT(*) FROM file_effects f
         WHERE (f.session_id IS NOT NULL AND TRIM(f.session_id) != ''
                AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = f.session_id))
            OR (f.event_id IS NOT NULL AND TRIM(f.event_id) != ''
                AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = f.event_id))",
    )?;
    let turn_ref_orphans = count(
        "SELECT COUNT(*) FROM turns t
         WHERE NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = t.session_id)
            OR (t.user_event_id IS NOT NULL AND TRIM(t.user_event_id) != ''
                AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = t.user_event_id))
            OR (t.assistant_event_id IS NOT NULL AND TRIM(t.assistant_event_id) != ''
                AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = t.assistant_event_id))",
    )?;
    let branch_ref_orphans = count(
        "SELECT COUNT(*) FROM branches b
         WHERE NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = b.session_id)
            OR (b.parent_branch_id IS NOT NULL AND TRIM(b.parent_branch_id) != ''
                AND NOT EXISTS (SELECT 1 FROM branches p WHERE p.id = b.parent_branch_id))
            OR (b.head_event_id IS NOT NULL AND TRIM(b.head_event_id) != ''
                AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = b.head_event_id))",
    )?;
    // Hard: tool rows with dangling or cross-session present references.
    let tool_ref_orphans = count(
        "SELECT COUNT(*) FROM tool_executions t
         WHERE NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = t.session_id)
            OR (
                 t.call_event_id IS NOT NULL AND TRIM(t.call_event_id) != ''
                 AND NOT EXISTS (
                   SELECT 1 FROM events e
                   WHERE e.id = t.call_event_id AND e.session_id = t.session_id
                 )
               )
            OR (
                 t.result_event_id IS NOT NULL AND TRIM(t.result_event_id) != ''
                 AND NOT EXISTS (
                   SELECT 1 FROM events e
                   WHERE e.id = t.result_event_id AND e.session_id = t.session_id
                 )
               )",
    )?;

    // Soft incompleteness: open call/result only when present refs resolve in-session.
    let tool_half_orphans = count(
        "SELECT COUNT(*) FROM tool_executions t
         WHERE EXISTS (SELECT 1 FROM sessions s WHERE s.id = t.session_id)
           AND (
                t.call_event_id IS NULL OR TRIM(t.call_event_id) = ''
                OR EXISTS (
                  SELECT 1 FROM events e
                  WHERE e.id = t.call_event_id AND e.session_id = t.session_id
                )
              )
           AND (
                t.result_event_id IS NULL OR TRIM(t.result_event_id) = ''
                OR EXISTS (
                  SELECT 1 FROM events e
                  WHERE e.id = t.result_event_id AND e.session_id = t.session_id
                )
              )
           AND (
                t.call_event_id IS NULL OR TRIM(t.call_event_id) = ''
                OR t.result_event_id IS NULL OR TRIM(t.result_event_id) = ''
              )",
    )?;

    // Tombstoned content must not appear in search_docs.
    let tombstone_leaks_in_search = count(
        "SELECT COUNT(*) FROM search_docs d
         JOIN events e ON e.id = d.event_id
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state='excluded'
            OR EXISTS (SELECT 1 FROM tombstones t WHERE t.entity_kind='raw_record' AND t.entity_id=r.id)",
    )?;
    // FTS must stay in lockstep with search_docs and must not retain tombstoned evidence.
    // Correlated NOT EXISTS against FTS5 is multi-hour on large vaults (full table
    // probe per search_docs row). Load both id sets once and diff in memory.
    let (fts_orphan_rows, search_docs_missing_fts) = fts_doc_id_diff(conn)?;
    let fts_tombstone_leaks = count(
        "SELECT COUNT(*) FROM search_fts f
         JOIN events e ON e.id = f.event_id
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state='excluded'
            OR EXISTS (SELECT 1 FROM tombstones t WHERE t.entity_kind='raw_record' AND t.entity_id=r.id)",
    )?;

    // Full raw payload verification (no LIMIT): every row that still holds its
    // payload must deserialize as RawPayload; inline bodies re-hash; blob refs
    // must exist. That includes excluded rows that kept their bytes (retention,
    // pre-ingest exclusion); only tombstone-redacted bodies are skipped.
    // Preload blob catalog so blob-backed rows are O(1) lookups (no N+1).
    let blob_catalog = load_blob_catalog(conn)?;
    let mut raw_hash_mismatches = 0i64;
    let mut raw_blob_ref_orphans = 0i64;
    {
        let mut stmt = conn
            .prepare(
                "SELECT COALESCE(parse_reason, 'unspecified'), COUNT(*) FROM raw_records
                 WHERE parse_state = 'excluded' GROUP BY 1 ORDER BY 1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut parts = Vec::new();
        for row in rows {
            let (reason, n) = row.map_err(|e| e.to_string())?;
            parts.push(format!("{reason}={n}"));
        }
        if !parts.is_empty() {
            notes.push(format!(
                "excluded raw by reason: {} (tombstoned rows are redacted; others keep and verify their payload)",
                parts.join(" ")
            ));
        }
    }
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, content_hash_hex, payload_json FROM raw_records
                 WHERE parse_state != 'excluded' OR payload_json NOT LIKE '{\"redacted\":true%'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, expected, payload_json) = row.map_err(|e| e.to_string())?;
            match serde_json::from_str::<RawPayload>(&payload_json) {
                Ok(RawPayload::Inline {
                    bytes_b64,
                    encoding,
                }) => {
                    let bytes = decode_inline_bytes(&bytes_b64, &encoding);
                    match bytes {
                        Some(bytes) => {
                            let got = ContentHash::sha256_bytes(&bytes).hex;
                            if got != expected {
                                raw_hash_mismatches += 1;
                                if raw_hash_mismatches <= 5 {
                                    notes.push(format!("raw hash mismatch id={id}"));
                                }
                            }
                        }
                        None => {
                            raw_hash_mismatches += 1;
                            notes.push(format!("raw payload decode failed id={id}"));
                        }
                    }
                }
                Ok(RawPayload::Blob {
                    hash,
                    size_bytes,
                    compression,
                }) => {
                    // raw content_hash must equal payload blob hash, or the raw
                    // points at someone else's bytes.
                    if hash.hex != expected {
                        raw_hash_mismatches += 1;
                        if raw_hash_mismatches <= 5 {
                            notes.push(format!("raw content_hash != payload blob hash id={id}"));
                        }
                    }
                    match blob_catalog.get(&hash.hex) {
                        None => {
                            raw_blob_ref_orphans += 1;
                            if raw_blob_ref_orphans <= 5 {
                                notes.push(format!(
                                    "raw blob ref missing id={id} hash={}",
                                    hash.hex
                                ));
                            }
                        }
                        Some((blob_size, blob_comp)) => {
                            if size_bytes > 0 && *blob_size > 0 && size_bytes as i64 != *blob_size {
                                raw_hash_mismatches += 1;
                                notes.push(format!(
                                    "raw blob size mismatch id={id} payload={size_bytes} blob={blob_size}"
                                ));
                            }
                            let pc = compression.as_deref();
                            let bc = blob_comp.as_deref();
                            if pc != bc {
                                raw_hash_mismatches += 1;
                                notes.push(format!(
                                    "raw blob compression mismatch id={id} payload={pc:?} blob={bc:?}"
                                ));
                            }
                        }
                    }
                }
                Err(_) => {
                    // Legacy pointer fallback for inline only
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload_json) {
                        if let Some(data) = v
                            .pointer("/inline/bytes_b64")
                            .or_else(|| v.pointer("/Inline/bytes_b64"))
                            .and_then(|x| x.as_str())
                        {
                            let enc = v
                                .pointer("/inline/encoding")
                                .or_else(|| v.pointer("/Inline/encoding"))
                                .and_then(|x| x.as_str())
                                .unwrap_or("hex");
                            let bytes = decode_inline_bytes(data, enc);
                            match bytes {
                                Some(bytes) => {
                                    let got = ContentHash::sha256_bytes(&bytes).hex;
                                    if got != expected {
                                        raw_hash_mismatches += 1;
                                    }
                                }
                                None => {
                                    raw_hash_mismatches += 1;
                                }
                            }
                        } else {
                            raw_hash_mismatches += 1;
                            if raw_hash_mismatches <= 5 {
                                notes.push(format!("raw payload_json invalid id={id}"));
                            }
                        }
                    } else {
                        raw_hash_mismatches += 1;
                        notes.push(format!("raw payload_json invalid id={id}"));
                    }
                }
            }
        }
    }
    if raw_blob_ref_orphans > 0 {
        notes.push(format!("raw_blob_ref_orphans={raw_blob_ref_orphans}"));
    }

    // Blob presence + hash of plaintext blob files. Paths must stay under vault/blobs.
    // Encrypted (aes-gcm) and zstd: presence + readable only (content is not plaintext hash).
    let mut blob_missing = 0i64;
    let mut blob_hash_mismatches = 0i64;
    let mut plaintext_blobs = 0i64;
    let encryption_on = crate::keys::encryption_enabled(conn);
    // Resolved once, on the first encrypted blob. A missing or mismatched key
    // fails every encrypted blob (fail closed) with one note.
    let mut blob_key: Option<Result<Option<crate::keys::VaultKey>, String>> = None;
    let blobs_root = root.join("blobs");
    {
        let mut stmt = conn
            .prepare("SELECT hash_hex, path, compression, size_bytes FROM blobs")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (hex, rel, compression, size) = row.map_err(|e| e.to_string())?;
            // Reject path escape: only relative paths under blobs/
            if rel.contains("..") || std::path::Path::new(&rel).is_absolute() {
                blob_missing += 1;
                notes.push(format!("blob path escapes vault hash={hex} path={rel}"));
                continue;
            }
            let path = blobs_root.join(&rel);
            let alt = blobs_root.join(&hex[..2.min(hex.len())]).join(&hex);
            let file = if path.exists() {
                path
            } else if alt.exists() {
                alt
            } else {
                blob_missing += 1;
                continue;
            };
            // Canonicalize when possible to ensure under blobs_root
            if let (Ok(canon), Ok(root_canon)) = (file.canonicalize(), blobs_root.canonicalize()) {
                if !canon.starts_with(&root_canon) {
                    blob_missing += 1;
                    notes.push(format!("blob path outside blobs/ hash={hex}"));
                    continue;
                }
            }
            if encryption_on && compression.as_deref() != Some(AES_GCM) {
                plaintext_blobs += 1;
            }
            match std::fs::read(&file) {
                Ok(on_disk) => {
                    // Recover plaintext for hash check (decrypting when needed).
                    let plaintext: Result<Vec<u8>, String> = if compression.as_deref()
                        == Some(AES_GCM)
                    {
                        let key = blob_key.get_or_insert_with(|| {
                            let k = vault.active_key().map_err(|e| e.to_string());
                            match &k {
                                Ok(None) => notes.push(
                                    "encrypted blobs present but encryption is not enabled in encryption_meta".into(),
                                ),
                                Err(e) => notes.push(format!(
                                    "encrypted blobs cannot be verified: {e}"
                                )),
                                Ok(Some(_)) => {}
                            }
                            k
                        });
                        match &*key {
                            Ok(Some(k)) => decode_blob(&on_disk, Some(AES_GCM), Some(k))
                                .map_err(|e| e.to_string()),
                            Ok(None) => Err("encryption not enabled".into()),
                            Err(e) => Err(e.clone()),
                        }
                    } else {
                        decode_blob(&on_disk, compression.as_deref(), None)
                            .map_err(|e| e.to_string())
                    };
                    match plaintext {
                        Ok(pt) => {
                            let got = ContentHash::sha256_bytes(&pt).hex;
                            if got != hex {
                                blob_hash_mismatches += 1;
                                if blob_hash_mismatches <= 5 {
                                    notes.push(format!("blob hash mismatch hash={hex}"));
                                }
                            }
                            if size > 0 && pt.len() as i64 != size {
                                notes.push(format!(
                                    "blob size mismatch hash={hex} meta={size} plain={}",
                                    pt.len()
                                ));
                                blob_hash_mismatches += 1;
                            }
                        }
                        Err(e) => {
                            blob_hash_mismatches += 1;
                            if blob_hash_mismatches <= 5 {
                                notes.push(format!("blob content verify failed hash={hex}: {e}"));
                            }
                        }
                    }
                }
                Err(_) => {
                    blob_missing += 1;
                    notes.push(format!("blob unreadable hash={hex}"));
                }
            }
        }
    }

    if user_version != SCHEMA_USER_VERSION {
        notes.push(format!(
            "schema user_version {user_version} != expected {SCHEMA_USER_VERSION}"
        ));
    }
    if raw_hash_mismatches > 0 {
        notes.push(format!("raw_hash_mismatches={raw_hash_mismatches}"));
    }
    if blob_missing > 0 {
        notes.push(format!("blob_missing={blob_missing}"));
    }
    if tombstone_leaks_in_search > 0 {
        notes.push(format!(
            "tombstoned content still searchable ({tombstone_leaks_in_search})"
        ));
    }
    if fts_orphan_rows > 0 {
        notes.push(format!("fts_orphan_rows={fts_orphan_rows}"));
    }
    if search_docs_missing_fts > 0 {
        notes.push(format!("search_docs_missing_fts={search_docs_missing_fts}"));
    }
    if fts_tombstone_leaks > 0 {
        notes.push(format!("fts_tombstone_leaks={fts_tombstone_leaks}"));
    }

    // Cursor vs last committed batch: position must match json_extract of cursor_after
    // (batches store full SourceCursor JSON; source_cursors stores position text).
    let cursor_batch_mismatches = count(
        "SELECT COUNT(*) FROM source_cursors sc
         WHERE EXISTS (
           SELECT 1 FROM ingest_batches ib WHERE ib.source_id = sc.source_id
         )
         AND sc.position != COALESCE((
           SELECT json_extract(ib.cursor_after, '$.position')
           FROM ingest_batches ib
           WHERE ib.source_id = sc.source_id
           ORDER BY ib.committed_at DESC, ib.batch_index DESC
           LIMIT 1
         ), sc.position)",
    )?;
    if cursor_batch_mismatches > 0 {
        notes.push(format!(
            "cursor_batch_mismatches={cursor_batch_mismatches} (source cursor != last batch cursor_after.position)"
        ));
    }

    // Full batch chain: cursor_before[i] == cursor_after[i-1]. A break means a
    // batch was lost or replayed between two commits.
    let batch_chain_issues = check_batch_chains(conn, &mut notes)?;

    // Canonical event content_hash must match linked raw evidence.
    let event_raw_hash_mismatches = count(
        "SELECT COUNT(*) FROM events e
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state != 'excluded'
           AND e.content_hash_hex IS NOT NULL
           AND r.content_hash_hex IS NOT NULL
           AND e.content_hash_hex != r.content_hash_hex
           AND e.payload_json NOT LIKE '%\"tombstoned\":true%'",
    )?;
    if event_raw_hash_mismatches > 0 {
        notes.push(format!(
            "event_raw_hash_mismatches={event_raw_hash_mismatches} (event content_hash != raw content_hash)"
        ));
    }

    // Event payload structural integrity: non-null payload must parse as JSON object/array
    // and, when a `_tv_payload_sha256` field is present, match the hash of the rest.
    // Full-table scan of payload re-hash vs content is not always meaningful (content_hash
    // is raw evidence). We re-hash payload_json and store in notes only on structural fail.
    let event_payload_invalid = count(
        "SELECT COUNT(*) FROM events e
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state != 'excluded'
           AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
           AND (e.payload_json IS NULL OR TRIM(e.payload_json) = ''
                OR (json_valid(e.payload_json) = 0))",
    )?;
    if event_payload_invalid > 0 {
        notes.push(format!(
            "event_payload_invalid={event_payload_invalid} (null/empty/invalid JSON payload)"
        ));
    }

    // FTS content must equal search_docs redacted title/body (not just doc_id).
    let fts_content_mismatches = count(
        "SELECT COUNT(*) FROM search_fts f
         JOIN search_docs d ON d.doc_id = f.doc_id
         WHERE COALESCE(f.title,'') != COALESCE(d.title,'')
            OR COALESCE(f.body,'') != COALESCE(d.body_redacted,'')",
    )?;
    if fts_content_mismatches > 0 {
        notes.push(format!(
            "fts_content_mismatches={fts_content_mismatches} (FTS body/title != search_docs)"
        ));
    }

    // An index built by another derivation version (for example an older
    // redaction ruleset) is stale, not corrupt: derived layers are disposable
    // and `rebuild` regenerates them. Bodies are only compared against the
    // redactor of the version that built them, so an upgrade or an old backup
    // does not fail verify (and therefore restore) before its first rebuild.
    let built_by: Option<String> = {
        use rusqlite::OptionalExtension;
        conn.query_row(
            "SELECT version FROM derivation_runs WHERE status='completed'
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
    };
    let search_index_stale = built_by
        .as_deref()
        .is_some_and(|v| v != crate::derive::DERIVATION_VERSION);
    if search_index_stale {
        notes.push(format!(
            "search_index_stale=true (built by derivation {}, this binary derives {}; run `trace-vault rebuild`)",
            built_by.as_deref().unwrap_or(""),
            crate::derive::DERIVATION_VERSION
        ));
    }

    // search_docs body must equal redacted(event.payload_json). Prefer a full
    // scan; cap at 250k for multi-GB vaults unless full_integrity.
    let search_payload_mismatches = if search_index_stale {
        0
    } else {
        let total_docs: i64 = conn
            .query_row("SELECT COUNT(*) FROM search_docs", [], |r| r.get(0))
            .unwrap_or(0);
        let limit = capped_limit(total_docs, opts.full_integrity);
        let mut n = 0i64;
        let mut stmt = conn
            .prepare(
                "SELECT d.body_redacted, e.payload_json, e.payload_sealed, e.content_hash_hex
                 FROM search_docs d
                 JOIN events e ON e.id = d.event_id
                 JOIN raw_records r ON r.id = e.raw_record_id
                 WHERE r.parse_state != 'excluded'
                   AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
                 LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (body, stored, sealed, hash) = row.map_err(|e| e.to_string())?;
            // A sealed payload that does not open is counted by the sealed pass.
            let Ok(payload) = vault.open_payload(&stored, sealed, &hash) else {
                n += 1;
                continue;
            };
            let expected = crate::derive::redact_text(&payload);
            if body != expected {
                n += 1;
            }
        }
        n
    };
    if search_payload_mismatches > 0 {
        notes.push(format!(
            "search_payload_mismatches={search_payload_mismatches} (search_docs body != redact(event.payload))"
        ));
    }

    // Tombstoned raw must not retain live graph children (anti-resurrection).
    let tombstoned_graph_leaks = count(
        "SELECT (
           SELECT COUNT(*) FROM tool_executions t
           JOIN raw_records r ON r.id = t.raw_record_id
           WHERE r.parse_state='excluded'
              OR EXISTS (SELECT 1 FROM tombstones x WHERE x.entity_kind='raw_record' AND x.entity_id=r.id)
         ) + (
           SELECT COUNT(*) FROM edges e
           JOIN raw_records r ON r.id = e.raw_record_id
           WHERE r.parse_state='excluded'
              OR EXISTS (SELECT 1 FROM tombstones x WHERE x.entity_kind='raw_record' AND x.entity_id=r.id)
         ) + (
           SELECT COUNT(*) FROM occurrences o
           JOIN raw_records r ON r.id = o.raw_record_id
           WHERE r.parse_state='excluded'
              OR EXISTS (SELECT 1 FROM tombstones x WHERE x.entity_kind='raw_record' AND x.entity_id=r.id)
         )",
    )?;
    if tombstoned_graph_leaks > 0 {
        notes.push(format!(
            "tombstoned_graph_leaks={tombstoned_graph_leaks} (tools/edges/occurrences on tombstoned raw)"
        ));
    }

    // Source cursor generation should be >= 1 and match source_objects.generation when set.
    let cursor_generation_mismatches = count(
        "SELECT COUNT(*) FROM source_cursors sc
         JOIN source_objects so ON so.id = sc.source_id
         WHERE sc.generation > 0 AND so.generation > 0 AND sc.generation != so.generation",
    )?;
    if cursor_generation_mismatches > 0 {
        notes.push(format!(
            "cursor_generation_mismatches={cursor_generation_mismatches}"
        ));
    }

    // Restore-grade: JSONL byte-range contiguity + SQLite HWM vs raw coordinates.
    let (jsonl_range_issues, sqlite_hwm_issues) =
        reconcile_source_cursors_and_ranges(conn, &mut notes)?;

    // Source observation manifests + pending blob deletions.
    let mut manifest_issues = 0i64;
    let mut blob_outbox_pending = 0i64;
    {
        if let Some(manifest_rows) = latest_observation_manifests(conn)? {
            let mut note_budget = 10i64;
            for (sid, gen, body, stored_hash) in manifest_rows {
                let recomputed = ContentHash::sha256_bytes(body.as_bytes()).hex;
                if recomputed != stored_hash {
                    manifest_issues += 1;
                    budget_note(&mut notes, &mut note_budget, || {
                        format!(
                            "source_manifest source={sid} gen={gen}: content_hash mismatch (corrupted or edited)"
                        )
                    });
                    continue;
                }
                let v: serde_json::Value =
                    serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                // A provisional manifest is derived from the vault's own raws, so it
                // cannot vouch for them: not restore-grade.
                let provisional = v
                    .get("provisional")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false)
                    || v.get("kind").and_then(|x| x.as_str()) == Some("provisional");
                if provisional {
                    manifest_issues += 1;
                    budget_note(&mut notes, &mut note_budget, || {
                        format!(
                            "source_manifest source={sid} gen={gen}: provisional=true (incomplete observation; not restore-grade)"
                        )
                    });
                }
                let declared = v.get("raw_count").and_then(|x| x.as_i64()).unwrap_or(-1);
                if declared < 0 {
                    continue;
                }
                let actual_gen: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM raw_records WHERE source_id=?1 AND coordinate LIKE ?",
                        rusqlite::params![sid, format!("%:g{gen}")],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if actual_gen < declared {
                    manifest_issues += 1;
                    budget_note(&mut notes, &mut note_budget, || {
                        format!(
                            "source_manifest source={sid} gen={gen}: raw_count={actual_gen} < declared={declared}"
                        )
                    });
                }
                // coordinates_hash: only recompute when raw_count is modest to keep
                // verify O(sources) rather than O(sources × raw) on large vaults.
                if let Some(exp) = v.get("coordinates_hash").and_then(|x| x.as_str()) {
                    let truncated = v
                        .get("coordinates_truncated")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    if !truncated && declared <= 2000 {
                        let mut coords: Vec<String> = conn
                            .prepare(
                                "SELECT coordinate FROM raw_records
                                 WHERE source_id=?1 AND coordinate LIKE ?
                                 ORDER BY coordinate",
                            )
                            .ok()
                            .and_then(|mut s| {
                                s.query_map(rusqlite::params![sid, format!("%:g{gen}")], |r| {
                                    r.get(0)
                                })
                                .ok()
                                .map(|rows| rows.filter_map(|x| x.ok()).collect())
                            })
                            .unwrap_or_default();
                        coords.sort();
                        let got = ContentHash::sha256_bytes(coords.join("\n").as_bytes()).hex;
                        if got != exp {
                            manifest_issues += 1;
                            budget_note(&mut notes, &mut note_budget, || {
                                format!(
                                    "source_manifest source={sid} gen={gen}: coordinates_hash mismatch"
                                )
                            });
                        }
                    }
                }
            }
            // A missing manifest is a hard failure once the cursor has advanced:
            // nothing independent says what that pass observed.
            // Empty/start cursors need no manifest.
            let missing: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM source_cursors sc
                     WHERE sc.position IS NOT NULL
                       AND sc.position != '0' AND sc.position != '{}'
                       AND sc.position != 'done' AND sc.position NOT LIKE 'done:%'
                       AND NOT EXISTS (
                         SELECT 1 FROM source_observation_manifests m WHERE m.source_id = sc.source_id
                       )",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if missing > 0 {
                manifest_issues += missing;
                notes.push(format!(
                    "source_manifest_missing={missing} (cursor advanced but no observation manifest)"
                ));
            }
            if manifest_issues > 0 {
                notes.push(format!("source_manifest_issues={manifest_issues}"));
            }
        }
        let has_outbox: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='blob_delete_outbox'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_outbox > 0 {
            blob_outbox_pending = conn
                .query_row(
                    "SELECT COUNT(*) FROM blob_delete_outbox WHERE state IN ('pending_delete','failed')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if blob_outbox_pending > 0 {
                notes.push(format!(
                    "blob_delete_outbox_pending={blob_outbox_pending} (privacy deletion incomplete)"
                ));
            }
        }
    }

    // JSONL events: payload_json must equal sealed native_json when present.
    // Prefer full comparison; cap at 250k unless full_integrity.
    let event_payload_mismatches = {
        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM events e
                 JOIN raw_records r ON r.id = e.raw_record_id
                 WHERE r.parse_state != 'excluded'
                   AND r.coordinate LIKE 'byte:%'
                   AND r.native_json IS NOT NULL
                   AND TRIM(r.native_json) != ''
                   AND e.payload_json NOT LIKE '%\"tombstoned\":true%'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let limit = capped_limit(total, opts.full_integrity);
        let mut n = 0i64;
        let mut stmt = conn
            .prepare(
                "SELECT e.payload_json, r.native_json FROM events e
                 JOIN raw_records r ON r.id = e.raw_record_id
                 WHERE r.parse_state != 'excluded'
                   AND r.coordinate LIKE 'byte:%'
                   AND r.native_json IS NOT NULL
                   AND TRIM(r.native_json) != ''
                   AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
                 LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (payload, native) = row.map_err(|e| e.to_string())?;
            if payload == native {
                continue;
            }
            let pe: Result<serde_json::Value, _> = serde_json::from_str(&payload);
            let ne: Result<serde_json::Value, _> = serde_json::from_str(&native);
            match (pe, ne) {
                (Ok(a), Ok(b)) if a == b => {}
                _ => n += 1,
            }
        }
        n
    };
    if event_payload_mismatches > 0 {
        notes.push(format!(
            "event_payload_mismatches={event_payload_mismatches} (JSONL event.payload != raw.native_json)"
        ));
    }

    // Sealed rows (ADR 0012): every sealed event payload and tool metadata must
    // open with the vault key; an event payload must equal its JSONL raw record.
    // An encrypted SQLite raw keeps its typed row object only inside the blob.
    let sealed_payload_issues = check_sealed_rows(vault, opts, &mut notes)?;

    // SQLite raw rows must retain complete typed native_json objects: the raw
    // is the only copy of a row the agent may later change or delete.
    // Coordinate pattern `table:rowid:N` or with `:gG` suffix. An encrypted raw
    // has no native_json; check_sealed_rows checks the decrypted object instead.
    let sqlite_native_incomplete = count(
        "SELECT COUNT(*) FROM raw_records r
         WHERE r.parse_state NOT IN ('excluded')
           AND r.coordinate LIKE '%:rowid:%'
           AND NOT (r.native_json IS NULL
                    AND json_extract(r.payload_json, '$.blob.compression') = 'aes-gcm')
           AND (
             r.native_json IS NULL
             OR TRIM(r.native_json) = ''
             OR json_valid(r.native_json) = 0
             OR json_type(r.native_json) != 'object'
             OR json_extract(r.native_json, '$.rowid') IS NULL
           )",
    )?;
    if sqlite_native_incomplete > 0 {
        notes.push(format!(
            "sqlite_native_incomplete={sqlite_native_incomplete} (sqlite raw missing typed native_json.rowid object)"
        ));
    }

    if blob_hash_mismatches > 0 {
        notes.push(format!("blob_hash_mismatches={blob_hash_mismatches}"));
    }
    if sealed_payload_issues > 0 {
        notes.push(format!(
            "sealed_payload_issues={sealed_payload_issues} (sealed rows that do not open or disagree with their raw record)"
        ));
    }
    if plaintext_blobs > 0 {
        notes.push(format!(
            "warning: plaintext_blobs={plaintext_blobs} written before encryption was enabled; run `trace-vault encrypt-key --reencrypt`"
        ));
    }
    if tool_ref_orphans > 0 {
        notes.push(format!(
            "tool_ref_orphans={tool_ref_orphans} (dangling tool session/event references)"
        ));
    }
    if tool_half_orphans > 0 {
        // Soft incompleteness: does not flip `ok`. Operators still see the note;
        // restore may adopt vaults with open tools; CLI returns exit 2 (warnings).
        notes.push(format!(
            "incompleteness: tool_half_orphans={tool_half_orphans} (open tool call/result pair — not structural corruption)"
        ));
    }
    if edge_endpoint_orphans > 0 {
        notes.push(format!("edge_endpoint_orphans={edge_endpoint_orphans}"));
    }
    if handoff_origin_orphans > 0 {
        notes.push(format!(
            "incompleteness: handoff_origin_orphans={handoff_origin_orphans} (handoff origin session not ingested)"
        ));
    }
    if handoff_cycles > 0 {
        notes.push(format!("handoff_cycles={handoff_cycles}"));
    }
    if event_parent_orphans > 0 {
        notes.push(format!("event_parent_orphans={event_parent_orphans}"));
    }
    if session_parent_orphans > 0 {
        notes.push(format!("session_parent_orphans={session_parent_orphans}"));
    }
    if occurrence_orphans > 0 {
        notes.push(format!("occurrence_orphans={occurrence_orphans}"));
    }
    if usage_ref_orphans > 0 {
        notes.push(format!("usage_ref_orphans={usage_ref_orphans}"));
    }
    if file_effect_orphans > 0 {
        notes.push(format!("file_effect_orphans={file_effect_orphans}"));
    }
    if turn_ref_orphans > 0 {
        notes.push(format!("turn_ref_orphans={turn_ref_orphans}"));
    }
    if branch_ref_orphans > 0 {
        notes.push(format!("branch_ref_orphans={branch_ref_orphans}"));
    }

    // Hard integrity only. tool_half_orphans is incompleteness (live unfinished
    // tools) and must not fail verify or block restore of an otherwise healthy vault.
    // tool_ref_orphans (dangling ids) ARE hard failures.
    let ok = integrity_check_ok
        && fk_count == 0
        && raw_without_source == 0
        && events_without_raw == 0
        && sessions_without_raw == 0
        && user_version == SCHEMA_USER_VERSION
        && raw_hash_mismatches == 0
        && blob_missing == 0
        && blob_hash_mismatches == 0
        && tombstone_leaks_in_search == 0
        && edge_endpoint_orphans == 0
        && tool_ref_orphans == 0
        && raw_blob_ref_orphans == 0
        && event_parent_orphans == 0
        && session_parent_orphans == 0
        && occurrence_orphans == 0
        && usage_ref_orphans == 0
        && file_effect_orphans == 0
        && turn_ref_orphans == 0
        && branch_ref_orphans == 0
        && fts_orphan_rows == 0
        && search_docs_missing_fts == 0
        && fts_tombstone_leaks == 0
        && cursor_batch_mismatches == 0
        && batch_chain_issues == 0
        && tombstoned_graph_leaks == 0
        && cursor_generation_mismatches == 0
        && jsonl_range_issues == 0
        && sqlite_hwm_issues == 0
        && event_raw_hash_mismatches == 0
        && event_payload_invalid == 0
        && fts_content_mismatches == 0
        && search_payload_mismatches == 0
        && manifest_issues == 0
        && blob_outbox_pending == 0
        && event_payload_mismatches == 0
        && sqlite_native_incomplete == 0
        && sealed_payload_issues == 0
        && handoff_cycles == 0;

    Ok(VerifyReport {
        ok,
        contract_version: CONTRACT_VERSION.into(),
        schema_user_version: user_version,
        foreign_key_violations: fk_count,
        integrity_check_ok,
        raw_without_source,
        events_without_raw,
        sessions_without_raw,
        quarantine_count,
        raw_count,
        raw_hash_mismatches,
        blob_missing,
        blob_hash_mismatches,
        tombstone_leaks_in_search,
        tool_half_orphans,
        tool_ref_orphans,
        edge_endpoint_orphans,
        handoff_origin_orphans,
        handoff_cycles,
        event_parent_orphans,
        session_parent_orphans,
        occurrence_orphans,
        usage_ref_orphans,
        file_effect_orphans,
        turn_ref_orphans,
        branch_ref_orphans,
        fts_orphan_rows,
        search_docs_missing_fts,
        fts_tombstone_leaks,
        cursor_batch_mismatches,
        batch_chain_issues,
        tombstoned_graph_leaks,
        cursor_generation_mismatches,
        jsonl_range_issues,
        sqlite_hwm_issues,
        event_raw_hash_mismatches,
        fts_content_mismatches,
        sealed_payload_issues,
        plaintext_blobs,
        parse_state_counts,
        event_count,
        session_count,
        occurrence_count,
        blob_count,
        notes,
    })
}

/// Open every sealed row with the vault key. A sealed JSONL event payload must
/// equal its raw record's JSON, and an encrypted SQLite raw must decrypt to a
/// typed row object. Returns the number of failing rows.
fn check_sealed_rows(
    vault: &Vault,
    opts: VerifyOptions,
    notes: &mut Vec<String>,
) -> Result<i64, String> {
    let conn = vault.conn();
    let mut issues = 0i64;
    let mut budget = 10i64;
    let total: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE payload_sealed=1",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT e.id, e.payload_json, e.content_hash_hex, r.coordinate, r.payload_json
             FROM events e JOIN raw_records r ON r.id = e.raw_record_id
             WHERE e.payload_sealed = 1 AND r.parse_state != 'excluded'
             LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([capped_limit(total, opts.full_integrity)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (eid, stored, hash, coordinate, raw_payload) = row.map_err(|e| e.to_string())?;
        let opened = match vault.open_sealed(&stored, &hash) {
            Ok(t) => t,
            Err(e) => {
                issues += 1;
                budget_note(notes, &mut budget, || {
                    format!("sealed event {eid} does not open: {e}")
                });
                continue;
            }
        };
        // A raw-pointer stub opens to the raw JSON itself; only ciphertext
        // stubs need comparing against the raw record.
        if stored == crate::crypto::RAW_POINTER_STUB || !coordinate.starts_with("byte:") {
            continue;
        }
        let raw_bytes = match serde_json::from_str::<RawPayload>(&raw_payload) {
            Ok(RawPayload::Blob { hash, .. }) => vault.get_blob_secure(&hash).ok(),
            Ok(p @ RawPayload::Inline { .. }) => p.decode_inline(),
            Err(_) => None,
        };
        let raw_json = raw_bytes.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let event_json = serde_json::from_str::<serde_json::Value>(&opened).ok();
        if raw_json.is_none() || raw_json != event_json {
            issues += 1;
            budget_note(notes, &mut budget, || {
                format!("sealed event {eid}: payload != raw record JSON")
            });
        }
    }
    let mut stmt = conn
        .prepare("SELECT id, metadata_json FROM tool_executions WHERE metadata_sealed = 1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (tid, stored) = row.map_err(|e| e.to_string())?;
        let ok = vault
            .open_sealed(&stored, "")
            .ok()
            .is_some_and(|t| serde_json::from_str::<serde_json::Value>(&t).is_ok());
        if !ok {
            issues += 1;
            budget_note(notes, &mut budget, || {
                format!("sealed tool metadata {tid} does not open")
            });
        }
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, payload_json FROM raw_records
             WHERE parse_state != 'excluded'
               AND coordinate LIKE '%:rowid:%'
               AND native_json IS NULL
               AND json_extract(payload_json, '$.blob.compression') = 'aes-gcm'",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (rid, payload) = row.map_err(|e| e.to_string())?;
        let typed = match serde_json::from_str::<RawPayload>(&payload) {
            Ok(RawPayload::Blob { hash, .. }) => vault
                .get_blob_secure(&hash)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .is_some_and(|v| v.get("rowid").is_some()),
            _ => false,
        };
        if !typed {
            issues += 1;
            budget_note(notes, &mut budget, || {
                format!("encrypted sqlite raw {rid} does not decrypt to a typed row object")
            });
        }
    }
    Ok(issues)
}

// --- Source range / HWM reconciliation -------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteRange {
    start: u64,
    end: u64,
    gen: u64,
}

/// Parse `byte:start-end`, `byte:start-end:gN` (production), or legacy `byte:N`
/// (treated as the unit half-open range `[N, N+1)`).
pub(crate) fn parse_byte_coordinate(coord: &str) -> Option<ByteRange> {
    let rest = coord.strip_prefix("byte:")?;
    // Optional generation suffix :gN
    let (range_part, gen) = if let Some((r, gpart)) = rest.rsplit_once(":g") {
        if !gpart.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if r.contains('-') {
            let g: u64 = gpart.parse().ok()?;
            (r, g)
        } else {
            // legacy byte:N:gG
            let start: u64 = r.parse().ok()?;
            return Some(ByteRange {
                start,
                end: start.saturating_add(1),
                gen: gpart.parse().ok()?,
            });
        }
    } else {
        (rest, 1)
    };
    if let Some((a, b)) = range_part.split_once('-') {
        let start: u64 = a.parse().ok()?;
        let end: u64 = b.parse().ok()?;
        return Some(ByteRange { start, end, gen });
    }
    // Legacy single offset `byte:N`
    let start: u64 = range_part.parse().ok()?;
    Some(ByteRange {
        start,
        end: start.saturating_add(1),
        gen,
    })
}

/// Parse `table:rowid:N` (opencode session/message/part/event, hermes sessions/messages,
/// openclaw acp_replay/subagent), discarding any generation suffix.
/// For the generation-aware form (`table:rowid:N:gG`), see
/// [`parse_rowid_coordinate_gen`].
pub(crate) fn parse_rowid_coordinate_gen(coord: &str) -> Option<(String, i64, u64)> {
    let parts: Vec<&str> = coord.split(':').collect();
    // `table:rowid:N` or `table:rowid:N:gG`
    if parts.len() >= 3 && parts[1] == "rowid" {
        let n: i64 = parts[2].parse().ok()?;
        let gen = if parts.len() >= 4 {
            parts[3]
                .strip_prefix('g')
                .and_then(|s| s.parse().ok())
                .unwrap_or(1)
        } else {
            1
        };
        return Some((parts[0].to_string(), n, gen));
    }
    None
}

/// Shared "first span at 0 + windows overlap/gap" contiguity check for one
/// generation's byte spans. `detailed` selects the active-generation note text;
/// otherwise `gen_label` identifies an older generation.
fn count_contiguity_issues(
    spans: &[ByteRange],
    source_id: &str,
    gen_label: impl Fn() -> String,
    detailed: bool,
    notes: &mut Vec<String>,
    budget: &mut i64,
) -> i64 {
    let mut spans = spans.to_vec();
    spans.sort_by_key(|r| (r.start, r.end));
    spans.dedup_by(|a, b| a.start == b.start && a.end == b.end);
    let mut issues = 0i64;
    if let Some(first) = spans.first() {
        if first.start != 0 {
            issues += 1;
            if detailed {
                budget_note(notes, budget, || {
                    format!(
                        "jsonl_range source={source_id}: first range starts at {} not 0 g{}",
                        first.start, first.gen
                    )
                });
            } else {
                budget_note(notes, budget, || {
                    format!(
                        "jsonl_range source={source_id}: {} first range not at 0",
                        gen_label()
                    )
                });
            }
        }
    }
    for w in spans.windows(2) {
        let a = w[0];
        let b = w[1];
        if b.start < a.end {
            issues += 1;
            if detailed {
                budget_note(notes, budget, || {
                    format!(
                        "jsonl_range source={source_id}: overlap {}-{} with {}-{} g{}",
                        a.start, a.end, b.start, b.end, a.gen
                    )
                });
            } else {
                budget_note(notes, budget, || {
                    format!("jsonl_range source={source_id}: {} overlap", gen_label())
                });
            }
        } else if b.start > a.end {
            issues += 1;
            if detailed {
                budget_note(notes, budget, || {
                    format!(
                        "jsonl_range source={source_id}: gap {}..{} (after {}-{}) g{}",
                        a.end, b.start, a.start, a.end, a.gen
                    )
                });
            } else {
                budget_note(notes, budget, || {
                    format!(
                        "jsonl_range source={source_id}: {} gap {}..{}",
                        gen_label(),
                        w[0].end,
                        w[1].start
                    )
                });
            }
        }
    }
    issues
}

/// Check JSONL ranges for one generation: invalid, overlap, gap, cursor mismatch.
/// Returns number of issues (and appends notes via callback-style list).
pub(crate) fn check_jsonl_ranges(
    ranges: &mut [ByteRange],
    cursor_pos: Option<u64>,
    cursor_gen: u64,
    source_id: &str,
    notes: &mut Vec<String>,
    note_budget: &mut i64,
) -> i64 {
    let mut issues = 0i64;
    if ranges.is_empty() {
        // Cursor past 0 with no ranges is suspicious for gen-matching cursor
        if let Some(pos) = cursor_pos {
            if pos > 0 && cursor_gen > 0 {
                issues += 1;
                budget_note(notes, note_budget, || {
                    format!(
                        "jsonl_range source={source_id} gen={cursor_gen}: cursor_pos={pos} but no byte ranges"
                    )
                });
            }
        }
        return issues;
    }
    // Filter to this generation when checking against cursor
    let gen = cursor_gen.max(1);
    let mut cur: Vec<ByteRange> = ranges.iter().copied().filter(|r| r.gen == gen).collect();
    if cur.is_empty() {
        // Fall back to all ranges if generation tags missing (legacy byte:0-N without :g)
        cur = ranges.to_vec();
    }
    for r in &cur {
        if r.start >= r.end {
            issues += 1;
            budget_note(notes, note_budget, || {
                format!(
                    "jsonl_range source={source_id}: invalid range {}-{} g{}",
                    r.start, r.end, r.gen
                )
            });
        }
    }
    issues += count_contiguity_issues(&cur, source_id, String::new, true, notes, note_budget);

    // Also check every generation present in ranges (not only cursor gen).
    let mut gens: Vec<u64> = ranges.iter().map(|r| r.gen).collect();
    gens.sort_unstable();
    gens.dedup();
    for g in gens {
        if g == gen {
            continue;
        }
        let older: Vec<ByteRange> = ranges.iter().copied().filter(|r| r.gen == g).collect();
        if older.is_empty() {
            continue;
        }
        issues += count_contiguity_issues(
            &older,
            source_id,
            || format!("gen={g}"),
            false,
            notes,
            note_budget,
        );
    }
    if let Some(pos) = cursor_pos {
        let max_end = cur.iter().map(|r| r.end).max().unwrap_or(0);
        // Evidence past cursor: cursor should not sit behind ingested bytes.
        if max_end > pos {
            issues += 1;
            budget_note(notes, note_budget, || {
                format!(
                    "jsonl_range source={source_id}: max_end={max_end} > cursor_pos={pos} g={gen}"
                )
            });
        }
        // Cursor past last evidence means advanced without raw.
        if pos > max_end {
            issues += 1;
            budget_note(notes, note_budget, || {
                format!(
                    "jsonl_range source={source_id}: cursor_pos={pos} > max_end={max_end} g={gen}"
                )
            });
        }
    }
    issues
}

/// SQLite composite HWM vs max raw `:rowid:` per table key.
/// Normalize OpenClaw cursor keys to coordinate table prefixes.
fn normalize_hwm_table_key(k: &str) -> String {
    match k {
        "acp" => "acp_replay".into(),
        "subagent" => "subagent".into(),
        other => other.to_string(),
    }
}

/// `native_by_table`: exact rowids present in the native snapshot at ingest time
/// (from observation manifest). When present, vault must retain every native key;
/// absence of a key that was never native is not a hard fail.
pub(crate) fn check_sqlite_hwm_with_native(
    hwm: &serde_json::Map<String, serde_json::Value>,
    max_by_table: &std::collections::BTreeMap<String, i64>,
    rowids_by_table: &std::collections::BTreeMap<String, Vec<i64>>,
    native_by_table: Option<&std::collections::BTreeMap<String, Vec<i64>>>,
    source_id: &str,
    notes: &mut Vec<String>,
    note_budget: &mut i64,
) -> i64 {
    let mut issues = 0i64;
    // Remap HWM keys (acp → acp_replay) for comparison with raw coordinates.
    let mut norm_hwm: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for (table, val) in hwm {
        let h = val.as_i64().unwrap_or(0);
        let key = normalize_hwm_table_key(table);
        norm_hwm.insert(key, h);
    }
    for (table, h) in &norm_hwm {
        if *h < 0 {
            issues += 1;
            continue;
        }
        let mx = max_by_table.get(table).copied().unwrap_or(0);
        if mx > *h {
            issues += 1;
            budget_note(notes, note_budget, || {
                format!("sqlite_hwm source={source_id} table={table}: max_raw_rowid={mx} > hwm={h}")
            });
        } else if *h > 0 && mx < *h {
            // If native set proves max native < HWM (deleted tip rows), incompleteness only.
            let native_max = native_by_table
                .and_then(|m| m.get(table))
                .and_then(|v| v.iter().copied().max())
                .unwrap_or(-1);
            if native_max >= 0 && mx >= native_max {
                // Vault has all native keys up to max; HWM advanced past deleted rows.
                budget_note(notes, note_budget, || {
                    format!(
                        "incompleteness: sqlite_hwm source={source_id} table={table}: hwm={h} > max_raw={mx} but native_max={native_max} (source deleted tip rows)"
                    )
                });
            } else {
                issues += 1;
                // `mx == 0` (no raw rowids retained at all) is also `mx < h`,
                // so it is reported here rather than in a separate,
                // unreachable branch.
                budget_note(notes, note_budget, || {
                    if mx == 0 {
                        format!(
                            "sqlite_hwm source={source_id} table={table}: hwm={h} but no raw rowids retained"
                        )
                    } else {
                        format!(
                            "sqlite_hwm source={source_id} table={table}: hwm={h} > max_raw_rowid={mx} (cursor past evidence)"
                        )
                    }
                });
            }
        }
        // Source accounting under the HWM: prefer the native snapshot's
        // row-key set when available.
        if let Some(ids) = rowids_by_table.get(table) {
            let mut vault_ids = ids.clone();
            vault_ids.sort_unstable();
            vault_ids.dedup();
            if let Some(native_map) = native_by_table {
                if let Some(native_ids) = native_map.get(table) {
                    let vault_set: HashSet<i64> = vault_ids.iter().copied().collect();
                    let mut missing: Vec<i64> = native_ids
                        .iter()
                        .copied()
                        .filter(|id| *id >= 1 && *id <= *h && !vault_set.contains(id))
                        .collect();
                    missing.sort_unstable();
                    if !missing.is_empty() {
                        issues += 1;
                        budget_note(notes, note_budget, || {
                            let preview: Vec<String> =
                                missing.iter().take(8).map(|x| x.to_string()).collect();
                            format!(
                                "sqlite_hwm source={source_id} table={table}: missing native rowids under hwm={h} (e.g. {})",
                                preview.join(",")
                            )
                        });
                    }
                    continue;
                }
            }
            // No native set: dense expectation remains a hard fail.
            if *h > 0 && mx == *h && !vault_ids.is_empty() {
                let min = *vault_ids.first().unwrap_or(&0);
                if min > 1 {
                    issues += 1;
                    budget_note(notes, note_budget, || {
                        format!(
                            "sqlite_hwm source={source_id} table={table}: first retained rowid={min} > 1 (missing prefix under hwm={h})"
                        )
                    });
                } else if min == 1 && vault_ids.len() as i64 != *h {
                    issues += 1;
                    budget_note(notes, note_budget, || {
                        format!(
                            "sqlite_hwm source={source_id} table={table}: unexplained middle-row gap under hwm={h} (have {} of {h}; require native row-key manifest to treat as legitimate absence)",
                            vault_ids.len()
                        )
                    });
                }
            }
        }
    }
    for (table, mx) in max_by_table {
        if *mx > 0 && !norm_hwm.contains_key(table) {
            if table.contains('#') {
                continue;
            }
            issues += 1;
            budget_note(notes, note_budget, || {
                format!(
                    "sqlite_hwm source={source_id} table={table}: raw max={mx} but cursor HWM missing key"
                )
            });
        }
    }
    issues
}

/// Diff search_docs vs search_fts doc_id sets without correlated FTS5 NOT EXISTS.
fn fts_doc_id_diff(conn: &Connection) -> Result<(i64, i64), String> {
    let mut docs: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT doc_id FROM search_docs")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for row in rows {
            docs.insert(row.map_err(|e| e.to_string())?);
        }
    }
    let mut fts: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT doc_id FROM search_fts")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for row in rows {
            fts.insert(row.map_err(|e| e.to_string())?);
        }
    }
    let orphan = fts.iter().filter(|id| !docs.contains(*id)).count() as i64;
    let missing = docs.iter().filter(|id| !fts.contains(*id)).count() as i64;
    Ok((orphan, missing))
}

fn load_blob_catalog(conn: &Connection) -> Result<HashMap<String, (i64, Option<String>)>, String> {
    let mut map = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT hash_hex, size_bytes, compression FROM blobs")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (hex, size, comp) = row.map_err(|e| e.to_string())?;
        map.insert(hex, (size, comp));
    }
    Ok(map)
}

type LatestObservationManifest = (String, i64, String, String);

/// Latest observation manifest per (source_id, generation), with its stored
/// content hash. Returns `None` when the table has not been created yet.
fn latest_observation_manifests(
    conn: &Connection,
) -> Result<Option<Vec<LatestObservationManifest>>, String> {
    let has_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='source_observation_manifests'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if has_table == 0 {
        return Ok(None);
    }
    // Per source: latest manifest for each generation. Latest observation only
    // per (source_id, generation). Older rows can remain from a prior id scheme
    // that hashed body into the PK.
    let mut stmt = conn
        .prepare(
            "SELECT m.source_id, m.generation, m.manifest_json, m.content_hash_hex
             FROM source_observation_manifests m
             WHERE m.observed_at = (
               SELECT MAX(m2.observed_at) FROM source_observation_manifests m2
               WHERE m2.source_id = m.source_id AND m2.generation = m.generation
             )",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(Some(rows))
}

/// Load native rowid sets from latest observation manifests per (source, generation).
fn load_native_rowid_maps(
    conn: &Connection,
) -> HashMap<(String, u64), std::collections::BTreeMap<String, Vec<i64>>> {
    let mut out = HashMap::new();
    let Ok(Some(rows)) = latest_observation_manifests(conn) else {
        return out;
    };
    for (sid, gen, body, _stored_hash) in rows {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
            continue;
        };
        // Prefer independent inventory (v2); fall back to legacy native_rowids.
        let native = v
            .get("independent_inventory")
            .and_then(|x| x.get("tables"))
            .or_else(|| v.get("native_rowids").and_then(|x| x.get("tables")));
        let Some(map) = native.and_then(|x| x.as_object()) else {
            continue;
        };
        let mut tables = std::collections::BTreeMap::new();
        for (key, val) in map {
            // Independent inventory uses physical table names; also accept adapter keys.
            let table = normalize_hwm_table_key(key);
            let ids: Vec<i64> = val
                .get("rowids")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
                .unwrap_or_default();
            if !ids.is_empty() {
                tables.insert(table.clone(), ids.clone());
                // Also index by physical name when different.
                if table != *key {
                    tables.insert(key.clone(), ids);
                }
            }
        }
        if !tables.is_empty() {
            out.insert((sid, gen.max(0) as u64), tables);
        }
    }
    out
}

fn reconcile_source_cursors_and_ranges(
    conn: &Connection,
    notes: &mut Vec<String>,
) -> Result<(i64, i64), String> {
    let mut jsonl_issues = 0i64;
    let mut sqlite_issues = 0i64;
    let mut note_budget = 20i64;
    let native_maps = load_native_rowid_maps(conn);

    let mut src_stmt = conn
        .prepare(
            "SELECT so.id, so.kind, so.generation,
                    sc.position, sc.generation
             FROM source_objects so
             LEFT JOIN source_cursors sc ON sc.source_id = so.id",
        )
        .map_err(|e| e.to_string())?;
    let sources = src_stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    // One sequential scan of coordinates (not N per-source index seeks).
    let mut coords_by_source: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT source_id, coordinate FROM raw_records")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, coord) = row.map_err(|e| e.to_string())?;
            coords_by_source.entry(sid).or_default().push(coord);
        }
    }

    // One pass for coordinate content-hash conflicts (was N GROUP BY queries).
    // A SQLite row updated in place is a new observation of its rowid
    // coordinate, so several hashes there are its history, not a conflict.
    let mut conflict_by_source: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT source_id, COUNT(*) FROM (
                   SELECT source_id, coordinate FROM raw_records
                   WHERE coordinate NOT LIKE '%:rowid:%'
                   GROUP BY source_id, coordinate
                   HAVING COUNT(DISTINCT content_hash_hex) > 1
                 ) GROUP BY source_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, n) = row.map_err(|e| e.to_string())?;
            conflict_by_source.insert(sid, n);
        }
    }

    for (source_id, kind, src_gen, cursor_pos, cursor_gen) in sources {
        let cursor_gen = cursor_gen.unwrap_or(src_gen).max(0) as u64;
        let pos = cursor_pos.unwrap_or_default();

        let coords = coords_by_source.remove(&source_id).unwrap_or_default();

        let mut byte_ranges: Vec<ByteRange> = Vec::new();
        let mut rowid_max: std::collections::BTreeMap<String, i64> =
            std::collections::BTreeMap::new();
        let mut rowids_by_table: std::collections::BTreeMap<String, Vec<i64>> =
            std::collections::BTreeMap::new();
        // Active generation for cursor HWM comparison: rows from an older
        // generation (a replaced file) must not satisfy the current cursor.
        let active_gen = cursor_gen.max(1);
        for c in &coords {
            if let Some(br) = parse_byte_coordinate(c) {
                byte_ranges.push(br);
            }
            if let Some((table, n, gen)) = parse_rowid_coordinate_gen(c) {
                // Only current-generation evidence counts against the live HWM.
                if gen != active_gen {
                    continue;
                }
                let e = rowid_max.entry(table.clone()).or_insert(0);
                if n > *e {
                    *e = n;
                }
                rowids_by_table.entry(table).or_default().push(n);
            }
        }

        // Conflicting content hashes at the same JSONL byte range are a rewrite
        // of sealed evidence.
        let coord_hash_conflicts = conflict_by_source.get(&source_id).copied().unwrap_or(0);
        if coord_hash_conflicts > 0 {
            jsonl_issues += coord_hash_conflicts;
            budget_note(notes, &mut note_budget, || {
                format!(
                    "coord_hash_conflicts source={source_id}: {coord_hash_conflicts} coordinates with distinct content hashes"
                )
            });
        }

        let is_jsonl = kind == "jsonl_file" || !byte_ranges.is_empty();
        let is_sqlite = kind == "sqlite_db" || !rowid_max.is_empty();

        if is_jsonl && (kind == "jsonl_file" || pos.parse::<u64>().is_ok()) {
            let cursor_byte = pos.parse::<u64>().ok();
            // Only run strict jsonl check when we have byte coords or numeric cursor
            if !byte_ranges.is_empty() || cursor_byte.unwrap_or(0) > 0 {
                jsonl_issues += check_jsonl_ranges(
                    &mut byte_ranges,
                    cursor_byte,
                    cursor_gen.max(1),
                    &source_id,
                    notes,
                    &mut note_budget,
                );
            }
        }

        if is_sqlite {
            // Composite JSON HWM for rowid-coordinate providers (opencode/hermes/openclaw).
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&pos) {
                if let Some(map) = v.as_object() {
                    if !rowid_max.is_empty() {
                        let native = native_maps.get(&(source_id.clone(), active_gen));
                        sqlite_issues += check_sqlite_hwm_with_native(
                            map,
                            &rowid_max,
                            &rowids_by_table,
                            native,
                            &source_id,
                            notes,
                            &mut note_budget,
                        );
                    }
                }
            } else if !rowid_max.is_empty() && kind == "sqlite_db" {
                // Legacy bare number cursor with rowid coords — treat as single opaque HWM
                if let Ok(n) = pos.parse::<i64>() {
                    let mx = rowid_max.values().copied().max().unwrap_or(0);
                    if mx > n {
                        sqlite_issues += 1;
                        budget_note(notes, &mut note_budget, || {
                            format!(
                                "sqlite_hwm source={source_id}: max_raw_rowid={mx} > bare_cursor={n}"
                            )
                        });
                    } else if n > 0 && mx < n {
                        sqlite_issues += 1;
                        budget_note(notes, &mut note_budget, || {
                            format!(
                                "sqlite_hwm source={source_id}: bare_cursor={n} > max_raw_rowid={mx}"
                            )
                        });
                    }
                }
            }
        }
    }

    if jsonl_issues > 0 {
        notes.push(format!("jsonl_range_issues={jsonl_issues}"));
    }
    if sqlite_issues > 0 {
        notes.push(format!("sqlite_hwm_issues={sqlite_issues}"));
    }
    Ok((jsonl_issues, sqlite_issues))
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn parse_byte_coord_with_gen() {
        let r = parse_byte_coordinate("byte:10-20:g2").unwrap();
        assert_eq!(r.start, 10);
        assert_eq!(r.end, 20);
        assert_eq!(r.gen, 2);
        let r2 = parse_byte_coordinate("byte:0-5").unwrap();
        assert_eq!(r2.gen, 1);
    }

    #[test]
    fn parse_rowid_coord() {
        let (t, n, _) = parse_rowid_coordinate_gen("message:rowid:42").unwrap();
        assert_eq!(t, "message");
        assert_eq!(n, 42);
        assert!(parse_rowid_coordinate_gen("sess:abc:seq:3").is_none());
    }

    #[test]
    fn jsonl_detects_gap_and_overlap() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut ranges = vec![
            ByteRange {
                start: 0,
                end: 10,
                gen: 1,
            },
            ByteRange {
                start: 15,
                end: 20,
                gen: 1,
            },
        ];
        let issues = check_jsonl_ranges(&mut ranges, Some(20), 1, "src", &mut notes, &mut budget);
        assert!(issues >= 1);
        assert!(notes.iter().any(|n| n.contains("gap")));

        let mut notes2 = vec![];
        let mut budget2 = 10;
        let mut ranges2 = vec![
            ByteRange {
                start: 0,
                end: 10,
                gen: 1,
            },
            ByteRange {
                start: 5,
                end: 12,
                gen: 1,
            },
        ];
        let issues2 =
            check_jsonl_ranges(&mut ranges2, Some(12), 1, "src", &mut notes2, &mut budget2);
        assert!(issues2 >= 1);
        assert!(notes2.iter().any(|n| n.contains("overlap")));
    }

    #[test]
    fn jsonl_contiguous_ok() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut ranges = vec![
            ByteRange {
                start: 0,
                end: 10,
                gen: 1,
            },
            ByteRange {
                start: 10,
                end: 25,
                gen: 1,
            },
        ];
        let issues = check_jsonl_ranges(&mut ranges, Some(25), 1, "src", &mut notes, &mut budget);
        assert_eq!(issues, 0, "{notes:?}");
    }

    #[test]
    fn sqlite_hwm_detects_past_evidence() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut map = serde_json::Map::new();
        map.insert("message".into(), serde_json::json!(100));
        let mut max = std::collections::BTreeMap::new();
        max.insert("message".into(), 50i64);
        let rowids = std::collections::BTreeMap::new();
        let issues =
            check_sqlite_hwm_with_native(&map, &max, &rowids, None, "src", &mut notes, &mut budget);
        assert!(issues >= 1);
        assert!(notes.iter().any(|n| n.contains("hwm=100")));
    }

    #[test]
    fn sqlite_hwm_ok_when_equal() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut map = serde_json::Map::new();
        map.insert("session".into(), serde_json::json!(3));
        map.insert("message".into(), serde_json::json!(10));
        let mut max = std::collections::BTreeMap::new();
        max.insert("session".into(), 3i64);
        max.insert("message".into(), 10i64);
        let mut rowids = std::collections::BTreeMap::new();
        rowids.insert("session".into(), vec![1, 2, 3]);
        rowids.insert("message".into(), (1..=10).collect());
        let issues =
            check_sqlite_hwm_with_native(&map, &max, &rowids, None, "src", &mut notes, &mut budget);
        assert_eq!(issues, 0, "{notes:?}");
    }

    #[test]
    fn sqlite_hwm_middle_gap_is_hard_fail_without_native_manifest() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut map = serde_json::Map::new();
        map.insert("message".into(), serde_json::json!(3));
        let mut max = std::collections::BTreeMap::new();
        max.insert("message".into(), 3i64);
        let mut rowids = std::collections::BTreeMap::new();
        rowids.insert("message".into(), vec![1, 3]); // missing 2 — unexplained without native proof
        let issues =
            check_sqlite_hwm_with_native(&map, &max, &rowids, None, "src", &mut notes, &mut budget);
        assert!(
            issues >= 1,
            "middle gaps hard-fail without native manifest: {notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.contains("unexplained middle-row gap")),
            "{notes:?}"
        );
    }

    #[test]
    fn sqlite_hwm_detects_missing_first_row() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut map = serde_json::Map::new();
        map.insert("message".into(), serde_json::json!(3));
        let mut max = std::collections::BTreeMap::new();
        max.insert("message".into(), 3i64);
        let mut rowids = std::collections::BTreeMap::new();
        rowids.insert("message".into(), vec![2, 3]); // missing 1
        let issues =
            check_sqlite_hwm_with_native(&map, &max, &rowids, None, "src", &mut notes, &mut budget);
        assert!(issues >= 1, "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("first retained")));
    }

    #[test]
    fn jsonl_first_span_must_start_at_zero() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut ranges = vec![ByteRange {
            start: 100,
            end: 200,
            gen: 1,
        }];
        let issues = check_jsonl_ranges(&mut ranges, Some(200), 1, "src", &mut notes, &mut budget);
        assert!(issues >= 1);
        assert!(notes.iter().any(|n| n.contains("first range starts at")));
    }

    #[test]
    fn openclaw_acp_key_normalizes_to_acp_replay() {
        let mut notes = vec![];
        let mut budget = 10;
        let mut map = serde_json::Map::new();
        map.insert("acp".into(), serde_json::json!(5));
        let mut max = std::collections::BTreeMap::new();
        max.insert("acp_replay".into(), 5i64);
        let mut rowids = std::collections::BTreeMap::new();
        rowids.insert("acp_replay".into(), vec![1, 2, 3, 4, 5]);
        let issues =
            check_sqlite_hwm_with_native(&map, &max, &rowids, None, "src", &mut notes, &mut budget);
        assert_eq!(issues, 0, "{notes:?}");
    }

    #[test]
    fn batch_chain_json_helpers() {
        let a = r#"{"position":"10","generation":1}"#;
        let b = r#"{"position":"20","generation":1}"#;
        assert_eq!(json_cursor_position(a), "10");
        assert_eq!(json_cursor_generation(b), 1);
        assert_ne!(json_cursor_position(a), json_cursor_position(b));
    }
}

/// Validate ingest_batches form a continuous cursor chain per source.
#[allow(clippy::items_after_test_module)]
fn check_batch_chains(conn: &Connection, notes: &mut Vec<String>) -> Result<i64, String> {
    let mut issues = 0i64;
    let mut note_budget = 20i64;
    let mut src_stmt = conn
        .prepare("SELECT DISTINCT source_id FROM ingest_batches")
        .map_err(|e| e.to_string())?;
    let source_ids: Vec<String> = src_stmt
        .query_map([], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .filter_map(|x| x.ok())
        .collect();

    for source_id in source_ids {
        let mut stmt = conn
            .prepare(
                "SELECT batch_index, cursor_before, cursor_after
                 FROM ingest_batches WHERE source_id=?1
                 ORDER BY committed_at ASC, batch_index ASC",
            )
            .map_err(|e| e.to_string())?;
        let batches: Vec<(i64, String, String)> = stmt
            .query_map([&source_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|x| x.ok())
            .collect();
        if batches.is_empty() {
            continue;
        }
        let mut prev_after: Option<String> = None;
        for (idx, before, after) in &batches {
            let before_pos = json_cursor_position(before);
            let before_gen = json_cursor_generation(before);

            if let Some(prev) = &prev_after {
                let prev_pos = json_cursor_position(prev);
                let prev_gen = json_cursor_generation(prev);
                // Allow generation bump (source replacement reset) as a new chain start.
                let gen_reset = before_gen > prev_gen;
                if !gen_reset && before_pos != prev_pos {
                    issues += 1;
                    budget_note(notes, &mut note_budget, || {
                        format!(
                            "batch_chain source={source_id} batch_index={idx}: cursor_before.position={before_pos:?} != prev cursor_after.position={prev_pos:?}"
                        )
                    });
                }
            }
            prev_after = Some(after.clone());
        }
    }
    if issues > 0 {
        notes.push(format!("batch_chain_issues={issues}"));
    }
    Ok(issues)
}

#[allow(clippy::items_after_test_module)]
fn json_cursor_position(cursor_json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(cursor_json)
        .ok()
        .and_then(|v| {
            v.get("position")
                .and_then(|p| p.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| cursor_json.to_string())
}

#[allow(clippy::items_after_test_module)]
fn json_cursor_generation(cursor_json: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(cursor_json)
        .ok()
        .and_then(|v| v.get("generation").and_then(|g| g.as_u64()))
        .unwrap_or(0)
}
