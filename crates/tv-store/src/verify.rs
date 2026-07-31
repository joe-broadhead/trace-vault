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
        && cursor_generation_mismatches == 0;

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
        notes,
    })
}
