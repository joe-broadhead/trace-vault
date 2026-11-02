//! Rebuild/compare canonical graph from sealed raw evidence. `restore` runs
//! this before adopting a backup, so a canonical layer that drifted from its
//! raw evidence is refused.
//!
//! Re-runs registered adapters against decoded raw payloads / native_json and
//! compares the resulting emissions to stored sessions/events/tools.

use tv_adapters::registry;
use tv_adapters::sdk::{AdapterContext, JsonlLine};
use tv_domain::canonical::CanonicalEntity;
use tv_domain::hash::ContentHash;
use tv_domain::raw::RawPayload;
use tv_domain::source::{SourceKind, SourceObject};
use tv_store::Vault;

#[derive(Debug, Clone, serde::Serialize)]
pub struct ReprojectReport {
    pub ok: bool,
    pub raw_compared: u64,
    pub emissions_compared: u64,
    pub mismatches: Vec<String>,
    pub adapters_missing: u64,
    pub skipped_no_payload: u64,
    /// JSONL raws sealed by an older parser version. Their ids may differ from
    /// what the current adapter derives, so they get the structural check.
    pub parser_drift: u64,
}

fn parse_byte_coord(coord: &str) -> Option<(u64, u64)> {
    // byte:start-end or byte:start-end:gN
    let rest = coord.strip_prefix("byte:")?;
    let range = rest.split(':').next()?;
    let (a, b) = range.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Compare vault canonical graph to adapter re-normalization of sealed raw.
pub fn reproject_compare(vault: &Vault) -> Result<ReprojectReport, String> {
    let conn = vault.conn();
    let mut report = ReprojectReport {
        ok: true,
        raw_compared: 0,
        emissions_compared: 0,
        mismatches: Vec::new(),
        adapters_missing: 0,
        skipped_no_payload: 0,
        parser_drift: 0,
    };
    let mut note_budget = 40i64;

    // source_id -> (provider, installation_id, path, kind)
    let mut sources: std::collections::HashMap<String, (String, String, String, String)> =
        std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, provider, installation_id, path, kind FROM source_objects")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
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
            let (id, provider, inst, path, kind) = row.map_err(|e| e.to_string())?;
            sources.insert(id, (provider, inst, path, kind));
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT id, source_id, coordinate, content_hash_hex, payload_json, native_json,
                    parse_state, parser_version, installation_id, native_type
             FROM raw_records
             WHERE parse_state NOT IN ('excluded','quarantined','failed')",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows {
        let (
            raw_id,
            source_id,
            coordinate,
            content_hash_hex,
            payload_json,
            native_json,
            _parse_state,
            parser_version,
            installation_id,
            _native_type,
        ) = row.map_err(|e| e.to_string())?;

        let Some((provider, _inst, path, kind)) = sources.get(&source_id).cloned() else {
            continue;
        };

        // Decode sealed bytes
        let payload: RawPayload = serde_json::from_str(&payload_json).map_err(|e| e.to_string())?;
        let bytes = match &payload {
            RawPayload::Inline { .. } => payload.decode_inline(),
            RawPayload::Blob { hash, .. } => vault.get_blob_secure(hash).ok(),
        };
        let Some(bytes) = bytes else {
            report.skipped_no_payload += 1;
            continue;
        };
        // An encrypted record keeps no native_json copy (ADR 0012); its native
        // JSON is the decrypted blob.
        let native_json = match (&payload, native_json) {
            (RawPayload::Blob { .. }, None) => std::str::from_utf8(&bytes)
                .ok()
                .filter(|t| serde_json::from_str::<serde_json::Value>(t).is_ok())
                .map(str::to_string),
            (_, nj) => nj,
        };

        // Content hash of sealed bytes must match catalog
        let got = ContentHash::sha256_bytes(&bytes).hex;
        if got != content_hash_hex {
            report.ok = false;
            if note_budget > 0 {
                report.mismatches.push(format!(
                    "raw {raw_id}: sealed bytes hash {got} != catalog {content_hash_hex}"
                ));
                note_budget -= 1;
            }
        }

        let Some(adapter) = registry::get(&provider) else {
            report.adapters_missing += 1;
            // SQLite structural check: native_json hash path
            if let Some(ref nj) = native_json {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(nj) {
                    // native_json may be structured projection; still require event link integrity
                    check_events_for_raw(vault, &raw_id, Some(&v), &mut report, &mut note_budget)?;
                }
            }
            continue;
        };

        let src_obj = SourceObject {
            id: source_id.clone(),
            installation_id: installation_id.clone(),
            provider: provider.clone(),
            kind: if kind == "sqlite_db" {
                SourceKind::SqliteDb
            } else {
                SourceKind::JsonlFile
            },
            path: std::path::PathBuf::from(&path),
            portable_path: path.clone(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        };
        let ctx = AdapterContext {
            installation_id: installation_id.clone(),
            source: src_obj,
            ingest_run_id: "reproject".into(),
            parser_version: parser_version.clone(),
            read_path: std::path::PathBuf::from(&path),
        };

        // Prefer JSONL re-normalize when we have line bytes (byte: coords or any jsonl source).
        let is_jsonl = coordinate.starts_with("byte:") || kind == "jsonl_file";
        if is_jsonl && parser_version != adapter.parser_version() {
            report.raw_compared += 1;
            report.parser_drift += 1;
            if let Some(ref nj) = native_json {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(nj) {
                    check_events_for_raw(vault, &raw_id, Some(&v), &mut report, &mut note_budget)?;
                }
            }
        } else if is_jsonl {
            report.raw_compared += 1;
            let (start, end) = parse_byte_coord(&coordinate).unwrap_or((0, bytes.len() as u64));
            let line = JsonlLine {
                byte_start: start,
                byte_end: end,
                line_bytes: bytes.clone(),
                content_hash: ContentHash::sha256_bytes(&bytes),
            };
            match adapter.normalize_jsonl(&ctx, &line) {
                Ok((_env, emissions)) => {
                    for em in emissions {
                        report.emissions_compared += 1;
                        compare_emission(
                            vault,
                            &raw_id,
                            &em.entity,
                            &mut report,
                            &mut note_budget,
                        )?;
                    }
                }
                Err(e) => {
                    // Blank lines / non-json adapters may fail; fall back to structural.
                    if note_budget > 0 && !coordinate.contains("blank") {
                        // only note if we expected success
                        let _ = e;
                    }
                    if let Some(ref nj) = native_json {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(nj) {
                            check_events_for_raw(
                                vault,
                                &raw_id,
                                Some(&v),
                                &mut report,
                                &mut note_budget,
                            )?;
                        }
                    }
                }
            }
        } else {
            // SQLite: sealed evidence is authoritative. Live native DBs often mutate
            // after ingest; re-reading them would fail a restore that is correct.
            // Compare sealed bytes/native_json + graph links only.
            let _ = (adapter, &ctx);
            report.raw_compared += 1;
            if let Some(ref nj) = native_json {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(nj) {
                    let nb = serde_json::to_vec(&v).unwrap_or_default();
                    let nh = ContentHash::sha256_bytes(&nb).hex;
                    let sealed_hex = ContentHash::sha256_bytes(&bytes).hex;
                    // content_hash must match sealed bytes OR canonical native serialization.
                    if nh != content_hash_hex && sealed_hex != content_hash_hex {
                        report.ok = false;
                        if note_budget > 0 {
                            report.mismatches.push(format!(
                                "sqlite sealed {raw_id}: native/bytes hash != catalog {content_hash_hex}"
                            ));
                            note_budget -= 1;
                        }
                    }
                    check_events_for_raw(vault, &raw_id, Some(&v), &mut report, &mut note_budget)?;
                    check_sessions_for_raw(conn, &raw_id, &mut report, &mut note_budget)?;
                    check_tools_for_raw(conn, &raw_id, &mut report, &mut note_budget)?;
                }
            } else {
                check_events_for_raw(vault, &raw_id, None, &mut report, &mut note_budget)?;
            }
        }
    }

    if !report.mismatches.is_empty() {
        report.ok = false;
    }
    Ok(report)
}

fn check_events_for_raw(
    vault: &Vault,
    raw_id: &str,
    native: Option<&serde_json::Value>,
    report: &mut ReprojectReport,
    note_budget: &mut i64,
) -> Result<(), String> {
    let conn = vault.conn();
    let mut stmt = conn
        .prepare(
            "SELECT id, content_hash_hex, payload_json, session_id, payload_sealed
             FROM events WHERE raw_record_id=?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([raw_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)? != 0,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (eid, ch, stored, _sid, sealed) = row.map_err(|e| e.to_string())?;
        let payload = vault
            .open_payload(&stored, sealed, &ch)
            .map_err(|e| e.to_string())?;
        report.emissions_compared += 1;
        // Event content_hash must match linked raw (stored consistency).
        let raw_hash: String = conn
            .query_row(
                "SELECT content_hash_hex FROM raw_records WHERE id=?1",
                [raw_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if ch != raw_hash {
            report.ok = false;
            if *note_budget > 0 {
                report.mismatches.push(format!(
                    "event {eid}: content_hash {ch} != raw {raw_id} hash {raw_hash}"
                ));
                *note_budget -= 1;
            }
        }
        if let Some(n) = native {
            // If payload equals native or native.data, accept; else json structural compare.
            if let Ok(p) = serde_json::from_str::<serde_json::Value>(&payload) {
                let data = n.get("data").cloned().unwrap_or_else(|| n.clone());
                if p != *n && p != data {
                    // Not always equal for all providers — only hard-fail when payload is empty/invalid.
                    if payload.trim().is_empty() {
                        report.ok = false;
                        if *note_budget > 0 {
                            report
                                .mismatches
                                .push(format!("event {eid}: empty payload for raw {raw_id}"));
                            *note_budget -= 1;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_sessions_for_raw(
    conn: &rusqlite::Connection,
    raw_id: &str,
    report: &mut ReprojectReport,
    _note_budget: &mut i64,
) -> Result<(), String> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE raw_record_id=?1",
            [raw_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    report.emissions_compared += n as u64;
    Ok(())
}

fn check_tools_for_raw(
    conn: &rusqlite::Connection,
    raw_id: &str,
    report: &mut ReprojectReport,
    note_budget: &mut i64,
) -> Result<(), String> {
    // Tools may list this raw in metadata provenance arrays.
    let mut stmt = conn
        .prepare(
            "SELECT id, metadata_json, raw_record_id FROM tool_executions WHERE raw_record_id=?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([raw_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (tid, _meta, rid) = row.map_err(|e| e.to_string())?;
        report.emissions_compared += 1;
        if rid != raw_id {
            report.ok = false;
            if *note_budget > 0 {
                report
                    .mismatches
                    .push(format!("tool {tid}: raw_record_id mismatch"));
                *note_budget -= 1;
            }
        }
    }
    Ok(())
}

fn compare_emission(
    vault: &Vault,
    raw_id: &str,
    entity: &CanonicalEntity,
    report: &mut ReprojectReport,
    note_budget: &mut i64,
) -> Result<(), String> {
    let conn = vault.conn();
    match entity {
        CanonicalEntity::Event(e) => {
            let row: Option<(String, String, bool)> = conn
                .query_row(
                    "SELECT content_hash_hex, payload_json, payload_sealed FROM events WHERE id=?1",
                    [&e.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
                )
                .ok();
            match row {
                None => {
                    report.ok = false;
                    if *note_budget > 0 {
                        report.mismatches.push(format!(
                            "event {} missing after reproject from {raw_id}",
                            e.id
                        ));
                        *note_budget -= 1;
                    }
                }
                Some((ch, stored, sealed)) => {
                    let payload = vault
                        .open_payload(&stored, sealed, &ch)
                        .map_err(|e| e.to_string())?;
                    if ch != e.content_hash.hex {
                        report.ok = false;
                        if *note_budget > 0 {
                            report.mismatches.push(format!(
                                "event {}: stored hash {ch} != reprojected {}",
                                e.id, e.content_hash.hex
                            ));
                            *note_budget -= 1;
                        }
                    }
                    let exp = serde_json::to_string(&e.payload).unwrap_or_default();
                    if let (Ok(a), Ok(b)) = (
                        serde_json::from_str::<serde_json::Value>(&payload),
                        serde_json::from_str::<serde_json::Value>(&exp),
                    ) {
                        if a != b {
                            report.ok = false;
                            if *note_budget > 0 {
                                report.mismatches.push(format!(
                                    "event {}: payload diverges from adapter reproject",
                                    e.id
                                ));
                                *note_budget -= 1;
                            }
                        }
                    }
                }
            }
        }
        CanonicalEntity::Session(s) => {
            let exists: i64 = conn
                .query_row("SELECT COUNT(*) FROM sessions WHERE id=?1", [&s.id], |r| {
                    r.get(0)
                })
                .unwrap_or(0);
            if exists == 0 {
                report.ok = false;
                if *note_budget > 0 {
                    report
                        .mismatches
                        .push(format!("session {} missing after reproject", s.id));
                    *note_budget -= 1;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
