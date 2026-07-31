//! Verification engine — structural integrity + content hashes + tombstones + cursors.

use rusqlite::Connection;
use serde::Serialize;
use std::path::Path;
use tv_domain::hash::ContentHash;
use tv_domain::raw::RawPayload;
use tv_domain::{CONTRACT_VERSION, SCHEMA_USER_VERSION};

use crate::security::{decrypt_blob, resolve_key_material};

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
    pub tombstoned_graph_leaks: i64,
    pub cursor_generation_mismatches: i64,
    /// JSONL byte-range overlaps/gaps/cursor mismatches (restore-grade).
    pub jsonl_range_issues: i64,
    /// SQLite per-table HWM vs max raw `:rowid:` coordinate mismatches.
    pub sqlite_hwm_issues: i64,
    pub notes: Vec<String>,
}

pub fn verify(conn: &Connection, root: &Path) -> Result<VerifyReport, String> {
    let user_version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;

    let mut notes = vec![];

    // SQLite page integrity
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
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

    // Soft graph integrity (no FK on these)
    // An edge is orphaned if EITHER endpoint is missing from events and sessions.
    let edge_endpoint_orphans = count(
        "SELECT COUNT(*) FROM edges e
         WHERE (
           NOT EXISTS (SELECT 1 FROM events x WHERE x.id=e.from_id)
           AND NOT EXISTS (SELECT 1 FROM sessions x WHERE x.id=e.from_id)
         ) OR (
           NOT EXISTS (SELECT 1 FROM events x WHERE x.id=e.to_id)
           AND NOT EXISTS (SELECT 1 FROM sessions x WHERE x.id=e.to_id)
         )",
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
    let fts_orphan_rows = count(
        "SELECT COUNT(*) FROM search_fts f
         WHERE NOT EXISTS (SELECT 1 FROM search_docs d WHERE d.doc_id = f.doc_id)",
    )?;
    let search_docs_missing_fts = count(
        "SELECT COUNT(*) FROM search_docs d
         WHERE NOT EXISTS (SELECT 1 FROM search_fts f WHERE f.doc_id = d.doc_id)",
    )?;
    let fts_tombstone_leaks = count(
        "SELECT COUNT(*) FROM search_fts f
         JOIN events e ON e.id = f.event_id
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state='excluded'
            OR EXISTS (SELECT 1 FROM tombstones t WHERE t.entity_kind='raw_record' AND t.entity_id=r.id)",
    )?;

    // Full raw payload verification (no LIMIT): every non-excluded row must
    // deserialize as RawPayload; inline bodies re-hash; blob refs must exist.
    let mut raw_hash_mismatches = 0i64;
    let mut raw_blob_ref_orphans = 0i64;
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, content_hash_hex, payload_json FROM raw_records
                 WHERE parse_state != 'excluded'",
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
                    let bytes = if encoding == "hex" {
                        hex::decode(&bytes_b64).ok()
                    } else {
                        base64::Engine::decode(
                            &base64::engine::general_purpose::STANDARD,
                            &bytes_b64,
                        )
                        .ok()
                    };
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
                    // raw content_hash must equal payload blob hash (audit P0-5).
                    if hash.hex != expected {
                        raw_hash_mismatches += 1;
                        if raw_hash_mismatches <= 5 {
                            notes.push(format!(
                                "raw content_hash != payload blob hash id={id}"
                            ));
                        }
                    }
                    let blob_row: Option<(i64, Option<String>)> = conn
                        .query_row(
                            "SELECT size_bytes, compression FROM blobs WHERE hash_hex=?1",
                            [&hash.hex],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .ok();
                    match blob_row {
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
                            if size_bytes > 0 && blob_size > 0 && size_bytes as i64 != blob_size {
                                raw_hash_mismatches += 1;
                                notes.push(format!(
                                    "raw blob size mismatch id={id} payload={size_bytes} blob={blob_size}"
                                ));
                            }
                            let pc = compression.as_deref();
                            let bc = blob_comp.as_deref();
                            if pc != bc {
                                // Treat encoding disagreement as integrity issue.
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
                            let bytes = if enc == "hex" {
                                hex::decode(data).ok()
                            } else {
                                base64::Engine::decode(
                                    &base64::engine::general_purpose::STANDARD,
                                    data,
                                )
                                .ok()
                            };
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
            match std::fs::read(&file) {
                Ok(on_disk) => {
                    // Recover plaintext for hash check when we can.
                    let plaintext: Result<Vec<u8>, String> = match compression.as_deref() {
                        Some("aes-gcm") => match resolve_key_material(root) {
                            Ok(Some(key)) => decrypt_blob(&key, &on_disk).map_err(|e| e.to_string()),
                            Ok(None) => {
                                // Encryption used but no key available — fail closed.
                                notes.push(format!(
                                    "aes-gcm blob without key (cannot verify) hash={hex}"
                                ));
                                Err("no key".into())
                            }
                            Err(e) => {
                                notes.push(format!("key resolve failed hash={hex}: {e}"));
                                Err(e.to_string())
                            }
                        },
                        Some("zstd") => zstd::decode_all(on_disk.as_slice())
                            .map_err(|e| format!("zstd decode: {e}")),
                        _ => Ok(on_disk),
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

    if blob_hash_mismatches > 0 {
        notes.push(format!("blob_hash_mismatches={blob_hash_mismatches}"));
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
        && tombstoned_graph_leaks == 0
        && cursor_generation_mismatches == 0
        && jsonl_range_issues == 0
        && sqlite_hwm_issues == 0;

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
        tombstoned_graph_leaks,
        cursor_generation_mismatches,
        jsonl_range_issues,
        sqlite_hwm_issues,
        notes,
    })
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
        // Avoid treating "byte:12" as rsplit on non-g — only if gpart is all digits
        if gpart.chars().all(|c| c.is_ascii_digit()) && r.contains('-') {
            let g: u64 = gpart.parse().ok()?;
            (r, g)
        } else if gpart.chars().all(|c| c.is_ascii_digit()) && !r.contains('-') {
            // legacy byte:N:gG
            let start: u64 = r.parse().ok()?;
            return Some(ByteRange {
                start,
                end: start.saturating_add(1),
                gen: gpart.parse().ok()?,
            });
        } else {
            (rest, 1)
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
/// openclaw acp_replay/subagent).
pub fn parse_rowid_coordinate(coord: &str) -> Option<(String, i64)> {
    let parts: Vec<&str> = coord.split(':').collect();
    if parts.len() == 3 && parts[1] == "rowid" {
        let n: i64 = parts[2].parse().ok()?;
        return Some((parts[0].to_string(), n));
    }
    None
}

/// StarTrace event coords: `sess:{session_id}:seq:{n}`
pub fn parse_startrace_seq_coordinate(coord: &str) -> Option<(String, i64)> {
    let rest = coord.strip_prefix("sess:")?;
    let (sid, seqpart) = rest.rsplit_once(":seq:")?;
    let n: i64 = seqpart.parse().ok()?;
    if sid.is_empty() || sid.contains('#') {
        return None;
    }
    // Skip meta/head markers: sess:id:meta:ts / sess:id:head
    if sid.contains(":meta") || seqpart.is_empty() {
        return None;
    }
    Some((sid.to_string(), n))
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
                if *note_budget > 0 {
                    notes.push(format!(
                        "jsonl_range source={source_id} gen={cursor_gen}: cursor_pos={pos} but no byte ranges"
                    ));
                    *note_budget -= 1;
                }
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
            if *note_budget > 0 {
                notes.push(format!(
                    "jsonl_range source={source_id}: invalid range {}-{} g{}",
                    r.start, r.end, r.gen
                ));
                *note_budget -= 1;
            }
        }
    }
    cur.sort_by_key(|r| (r.start, r.end));
    // Dedup exact duplicates (same start-end from re-observation) — keep one
    cur.dedup_by(|a, b| a.start == b.start && a.end == b.end);
    for w in cur.windows(2) {
        let a = w[0];
        let b = w[1];
        if b.start < a.end {
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "jsonl_range source={source_id}: overlap {}-{} with {}-{} g{}",
                    a.start, a.end, b.start, b.end, a.gen
                ));
                *note_budget -= 1;
            }
        } else if b.start > a.end {
            // Gap in covered byte stream for this generation
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "jsonl_range source={source_id}: gap {}..{} (after {}-{}) g{}",
                    a.end, b.start, a.start, a.end, a.gen
                ));
                *note_budget -= 1;
            }
        }
    }
    if let Some(pos) = cursor_pos {
        let max_end = cur.iter().map(|r| r.end).max().unwrap_or(0);
        // Evidence past cursor: cursor should not sit behind ingested bytes.
        if max_end > pos {
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "jsonl_range source={source_id}: max_end={max_end} > cursor_pos={pos} g={gen}"
                ));
                *note_budget -= 1;
            }
        }
        // Cursor far past last evidence (more than 0 bytes of unaccounted commit span).
        // Incomplete trailing line leaves cursor == max_end (reader does not advance).
        // If cursor < max_end handled above; if cursor > max_end something advanced without raw.
        if pos > max_end {
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "jsonl_range source={source_id}: cursor_pos={pos} > max_end={max_end} g={gen}"
                ));
                *note_budget -= 1;
            }
        }
    }
    issues
}

/// SQLite composite HWM vs max raw `:rowid:` per table key.
pub(crate) fn check_sqlite_hwm(
    hwm: &serde_json::Map<String, serde_json::Value>,
    max_by_table: &std::collections::BTreeMap<String, i64>,
    source_id: &str,
    notes: &mut Vec<String>,
    note_budget: &mut i64,
) -> i64 {
    let mut issues = 0i64;
    // Every HWM key with value > 0 must have matching max raw <= hwm, and ideally ==
    for (table, val) in hwm {
        let h = val.as_i64().unwrap_or(0);
        if h < 0 {
            issues += 1;
            continue;
        }
        let mx = max_by_table.get(table).copied().unwrap_or(0);
        if mx > h {
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "sqlite_hwm source={source_id} table={table}: max_raw_rowid={mx} > hwm={h}"
                ));
                *note_budget -= 1;
            }
        } else if h > 0 && mx < h {
            // Claimed consumption past any stored raw for this table
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "sqlite_hwm source={source_id} table={table}: hwm={h} > max_raw_rowid={mx} (cursor past evidence)"
                ));
                *note_budget -= 1;
            }
        }
    }
    // Raw tables with rowids but no HWM key (cursor missing a table that has evidence)
    for (table, mx) in max_by_table {
        if *mx > 0 && !hwm.contains_key(table) {
            // StarTrace seq maps use session ids as keys — skip non-rowid style
            if table.contains('#') {
                continue;
            }
            issues += 1;
            if *note_budget > 0 {
                notes.push(format!(
                    "sqlite_hwm source={source_id} table={table}: raw max={mx} but cursor HWM missing key"
                ));
                *note_budget -= 1;
            }
        }
    }
    issues
}

fn reconcile_source_cursors_and_ranges(
    conn: &Connection,
    notes: &mut Vec<String>,
) -> Result<(i64, i64), String> {
    let mut jsonl_issues = 0i64;
    let mut sqlite_issues = 0i64;
    let mut note_budget = 20i64;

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

    for (source_id, kind, src_gen, cursor_pos, cursor_gen) in sources {
        let cursor_gen = cursor_gen.unwrap_or(src_gen).max(0) as u64;
        let pos = cursor_pos.unwrap_or_default();

        // Collect raw coordinates for this source (all non-deleted evidence)
        let mut coord_stmt = conn
            .prepare("SELECT coordinate FROM raw_records WHERE source_id=?1")
            .map_err(|e| e.to_string())?;
        let coords: Vec<String> = coord_stmt
            .query_map([&source_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .filter_map(|x| x.ok())
            .collect();

        let mut byte_ranges: Vec<ByteRange> = Vec::new();
        let mut rowid_max: std::collections::BTreeMap<String, i64> =
            std::collections::BTreeMap::new();
        let mut star_seq_max: std::collections::BTreeMap<String, i64> =
            std::collections::BTreeMap::new();
        for c in &coords {
            if let Some(br) = parse_byte_coordinate(c) {
                byte_ranges.push(br);
            }
            if let Some((table, n)) = parse_rowid_coordinate(c) {
                let e = rowid_max.entry(table).or_insert(0);
                if n > *e {
                    *e = n;
                }
            }
            if let Some((sid, n)) = parse_startrace_seq_coordinate(c) {
                let e = star_seq_max.entry(sid).or_insert(-1);
                if n > *e {
                    *e = n;
                }
            }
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
            // Composite JSON HWM (opencode/hermes/openclaw) or StarTrace per-session seq map
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&pos) {
                if let Some(map) = v.as_object() {
                    if !rowid_max.is_empty() {
                        sqlite_issues += check_sqlite_hwm(
                            map,
                            &rowid_max,
                            &source_id,
                            notes,
                            &mut note_budget,
                        );
                    }
                    // StarTrace: keys are session_ids (and sid#meta / sid#head markers)
                    if !star_seq_max.is_empty() {
                        for (sid, mx) in &star_seq_max {
                            if sid.contains('#') {
                                continue;
                            }
                            let h = map.get(sid).and_then(|x| x.as_i64()).unwrap_or(-1);
                            if *mx > h {
                                sqlite_issues += 1;
                                if note_budget > 0 {
                                    notes.push(format!(
                                        "startrace_seq source={source_id} session={sid}: max_raw_seq={mx} > cursor={h}"
                                    ));
                                    note_budget -= 1;
                                }
                            } else if h >= 0 && *mx < h {
                                sqlite_issues += 1;
                                if note_budget > 0 {
                                    notes.push(format!(
                                        "startrace_seq source={source_id} session={sid}: cursor={h} > max_raw_seq={mx}"
                                    ));
                                    note_budget -= 1;
                                }
                            }
                        }
                    }
                }
            } else if !rowid_max.is_empty() && kind == "sqlite_db" {
                // Legacy bare number cursor with rowid coords — treat as single opaque HWM
                if let Ok(n) = pos.parse::<i64>() {
                    let mx = rowid_max.values().copied().max().unwrap_or(0);
                    if mx > n {
                        sqlite_issues += 1;
                        if note_budget > 0 {
                            notes.push(format!(
                                "sqlite_hwm source={source_id}: max_raw_rowid={mx} > bare_cursor={n}"
                            ));
                            note_budget -= 1;
                        }
                    } else if n > 0 && mx < n {
                        sqlite_issues += 1;
                        if note_budget > 0 {
                            notes.push(format!(
                                "sqlite_hwm source={source_id}: bare_cursor={n} > max_raw_rowid={mx}"
                            ));
                            note_budget -= 1;
                        }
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
        let (t, n) = parse_rowid_coordinate("message:rowid:42").unwrap();
        assert_eq!(t, "message");
        assert_eq!(n, 42);
        assert!(parse_rowid_coordinate("sess:abc:seq:3").is_none());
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
        let issues = check_sqlite_hwm(&map, &max, "src", &mut notes, &mut budget);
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
        let issues = check_sqlite_hwm(&map, &max, "src", &mut notes, &mut budget);
        assert_eq!(issues, 0, "{notes:?}");
    }
}
