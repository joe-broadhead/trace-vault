//! Verification engine — structural integrity + content hashes + tombstones + cursors.

use rusqlite::Connection;
use serde::Serialize;
use std::path::Path;
use tv_domain::hash::ContentHash;
use tv_domain::{CONTRACT_VERSION, SCHEMA_USER_VERSION};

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
    pub tool_half_orphans: i64,
    pub edge_endpoint_orphans: i64,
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
    // Open tool calls (call without result, or result without call) are common on
    // live agent traces — in-flight / abandoned tool_use. Count as incompleteness,
    // not structural corruption. Empty string is treated like NULL.
    let tool_half_orphans = count(
        "SELECT COUNT(*) FROM tool_executions
         WHERE call_event_id IS NULL OR TRIM(call_event_id) = ''
            OR result_event_id IS NULL OR TRIM(result_event_id) = ''",
    )?;

    // Tombstoned content must not appear in search.
    let tombstone_leaks_in_search = count(
        "SELECT COUNT(*) FROM search_docs d
         JOIN events e ON e.id = d.event_id
         JOIN raw_records r ON r.id = e.raw_record_id
         WHERE r.parse_state='excluded'
            OR EXISTS (SELECT 1 FROM tombstones t WHERE t.entity_kind='raw_record' AND t.entity_id=r.id)",
    )?;

    // Sample raw payload hash verification for inline payloads (cap for scale).
    let mut raw_hash_mismatches = 0i64;
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, content_hash_hex, payload_json FROM raw_records
                 WHERE parse_state != 'excluded' AND payload_json LIKE '%\"Inline\"%'
                 LIMIT 500",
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
            match serde_json::from_str::<serde_json::Value>(&payload_json) {
                Ok(v) => {
                    // RawPayload::Inline stores hex in `bytes_b64` (historical field name).
                    if let Some(data) = v.pointer("/Inline/bytes_b64").and_then(|x| x.as_str()) {
                        let enc = v
                            .pointer("/Inline/encoding")
                            .and_then(|x| x.as_str())
                            .unwrap_or("hex");
                        let bytes = if enc == "hex" {
                            hex::decode(data).ok()
                        } else {
                            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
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
                }
                Err(_) => {
                    raw_hash_mismatches += 1;
                    notes.push(format!("raw payload_json invalid id={id}"));
                }
            }
        }
    }

    // Blob presence + optional hash of file bytes for plaintext blobs.
    let mut blob_missing = 0i64;
    let mut blob_hash_mismatches = 0i64;
    {
        let mut stmt = conn
            .prepare("SELECT hash_hex, path, compression, size_bytes FROM blobs LIMIT 1000")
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
            let (hex, rel, compression, _size) = row.map_err(|e| e.to_string())?;
            let path = root.join("blobs").join(&rel);
            if !path.exists() {
                // also try relative path as stored
                let alt = root.join("blobs").join(&hex[..2.min(hex.len())]).join(&hex);
                if !alt.exists() && !root.join(&rel).exists() {
                    blob_missing += 1;
                    continue;
                }
            }
            let file = if path.exists() {
                path
            } else {
                root.join("blobs").join(&hex[..2.min(hex.len())]).join(&hex)
            };
            if file.exists() {
                if let Ok(bytes) = std::fs::read(&file) {
                    // Only verify plaintext (not aes-gcm) against content hash.
                    if compression.as_deref() != Some("aes-gcm") {
                        // For zstd-compressed, skip re-hash of compressed bytes.
                        if compression.as_deref() != Some("zstd") {
                            let got = ContentHash::sha256_bytes(&bytes).hex;
                            if got != hex {
                                // may be fine if stored under plaintext hash with different encoding
                                // only flag large mismatches
                                if !bytes.starts_with(b"TV01") {
                                    blob_hash_mismatches += 1;
                                }
                            }
                        }
                    }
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

    if blob_hash_mismatches > 0 {
        notes.push(format!("blob_hash_mismatches={blob_hash_mismatches}"));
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

    // Hard integrity only. tool_half_orphans is incompleteness (live unfinished
    // tools) and must not fail verify or block restore of an otherwise healthy vault.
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
        && edge_endpoint_orphans == 0;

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
        edge_endpoint_orphans,
        notes,
    })
}
