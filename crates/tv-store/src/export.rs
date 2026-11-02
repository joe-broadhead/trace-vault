//! Deterministic exports and portable evidence bundles.

use crate::vault::Vault;
use serde::Serialize;
use std::fs;
use std::io::Write;
use std::path::Path;
use tv_domain::hash::ContentHash;

#[derive(Debug, Serialize)]
pub struct ExportManifest {
    pub export_id: String,
    /// Content-addressed epoch from vault stats (not wall-clock) for determinism.
    pub created_at: String,
    pub contract_version: String,
    pub derivation_version: String,
    pub files: Vec<ExportFile>,
    pub include_raw: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

impl Vault {
    pub fn export_bundle(
        &self,
        dest_dir: &Path,
        include_raw: bool,
    ) -> Result<ExportManifest, crate::vault::StoreError> {
        fs::create_dir_all(dest_dir)?;
        // Deterministic export id from vault content counts + contract, so two
        // exports of the same vault state get the same id.
        let raw_n: i64 = self
            .conn()
            .query_row("SELECT COUNT(*) FROM raw_records", [], |r| r.get(0))?;
        let evt_n: i64 = self
            .conn()
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
        let sess_n: i64 = self
            .conn()
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
        let seed = format!(
            "export:{}:raw={raw_n}:evt={evt_n}:sess={sess_n}:raw={include_raw}",
            tv_domain::CONTRACT_VERSION
        );
        let export_id = ContentHash::sha256_bytes(seed.as_bytes()).hex;
        let created_at = format!("content-addressed:{export_id}");
        let mut files = Vec::new();

        // sessions (ordered for determinism)
        let sessions = self.list_sessions(10_000)?;
        files.push(write_json(dest_dir, "sessions.json", &sessions)?);

        // events
        let mut estmt = self.conn().prepare(
            "SELECT id, session_id, sequence, event_type, native_type, occurred_at, parent_event_id, content_hash_hex, raw_record_id
             FROM events ORDER BY session_id, COALESCE(sequence,0), id",
        )?;
        let events: Vec<serde_json::Value> = estmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "session_id": r.get::<_, String>(1)?,
                    "sequence": r.get::<_, Option<i64>>(2)?,
                    "event_type": r.get::<_, String>(3)?,
                    "native_type": r.get::<_, String>(4)?,
                    "occurred_at": r.get::<_, Option<String>>(5)?,
                    "parent_event_id": r.get::<_, Option<String>>(6)?,
                    "content_hash": r.get::<_, String>(7)?,
                    "raw_record_id": r.get::<_, String>(8)?,
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();
        files.push(write_json(dest_dir, "events.json", &events)?);

        // lineage edges
        let mut cstmt = self.conn().prepare(
            "SELECT id, from_id, to_id, correlation_type, confidence, evidence_json FROM correlations ORDER BY id",
        )?;
        let corrs: Vec<serde_json::Value> = cstmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "from_id": r.get::<_, String>(1)?,
                    "to_id": r.get::<_, String>(2)?,
                    "type": r.get::<_, String>(3)?,
                    "confidence": r.get::<_, f64>(4)?,
                    "evidence": r.get::<_, String>(5)?,
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();
        files.push(write_json(dest_dir, "correlations.json", &corrs)?);

        // turns
        let mut tstmt = self.conn().prepare(
            "SELECT id, session_id, sequence, status, summary, derivation_version FROM turns ORDER BY session_id, COALESCE(sequence,0), id",
        )?;
        let turns: Vec<serde_json::Value> = tstmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "session_id": r.get::<_, String>(1)?,
                    "sequence": r.get::<_, Option<i64>>(2)?,
                    "status": r.get::<_, String>(3)?,
                    "summary": r.get::<_, Option<String>>(4)?,
                    "derivation_version": r.get::<_, String>(5)?,
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();
        files.push(write_json(dest_dir, "turns.json", &turns)?);

        if include_raw {
            let mut rstmt = self.conn().prepare(
                "SELECT id, source_id, coordinate, content_hash_hex, native_type, parse_state, payload_json
                 FROM raw_records ORDER BY source_id, coordinate, id",
            )?;
            let raws: Vec<serde_json::Value> = rstmt
                .query_map([], |r| {
                    Ok(serde_json::json!({
                        "id": r.get::<_, String>(0)?,
                        "source_id": r.get::<_, String>(1)?,
                        "coordinate": r.get::<_, String>(2)?,
                        "content_hash": r.get::<_, String>(3)?,
                        "native_type": r.get::<_, String>(4)?,
                        "parse_state": r.get::<_, String>(5)?,
                        // Include sealed payload envelope (inline hex or blob ref) so
                        // include_raw is actual evidence, not metadata only.
                        "payload": r.get::<_, String>(6)?,
                    }))
                })?
                .filter_map(|x| x.ok())
                .collect();
            files.push(write_json(dest_dir, "raw_records.json", &raws)?);
        }

        // markdown summary
        let md = format!(
            "# trace-vault export\n\n- export_id: `{export_id}`\n- sessions: {}\n- events: {}\n- turns: {}\n- include_raw: {include_raw}\n",
            sessions.len(),
            events.len(),
            turns.len()
        );
        files.push(write_bytes(dest_dir, "README.md", md.as_bytes())?);

        let manifest = ExportManifest {
            export_id: export_id.clone(),
            created_at,
            contract_version: tv_domain::CONTRACT_VERSION.into(),
            derivation_version: crate::derive::DERIVATION_VERSION.into(),
            files: files.clone(),
            include_raw,
        };
        let _ = write_json(dest_dir, "manifest.json", &manifest)?;
        Ok(manifest)
    }

    pub fn export_ndjson_events(
        &self,
        path: &Path,
        redact: bool,
    ) -> Result<u64, crate::vault::StoreError> {
        let mut f = fs::File::create(path)?;
        // The ndjson file holds event bodies. Owner-only, same as the vault db,
        // whether or not the caller asked for the raw payload.
        crate::security::restrict_owner_file(path);
        let mut stmt = self.conn().prepare(
            "SELECT id, session_id, event_type, native_type, payload_json, payload_sealed, content_hash_hex
             FROM events ORDER BY session_id, COALESCE(sequence,0), id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)? != 0,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut n = 0u64;
        for row in rows {
            let (id, sid, et, nt, stored, sealed, hash) = row?;
            // The operator asked for event bodies: open encrypted ones.
            let payload = self.open_payload(&stored, sealed, &hash)?;
            let payload_value = if redact {
                let redacted = crate::derive::redact_text(&payload);
                serde_json::from_str::<serde_json::Value>(&redacted)
                    .unwrap_or(serde_json::Value::String(redacted))
            } else {
                serde_json::from_str::<serde_json::Value>(&payload).unwrap_or_default()
            };
            let line = serde_json::json!({
                "id": id, "session_id": sid, "event_type": et, "native_type": nt,
                "payload": payload_value
            });
            writeln!(f, "{}", line)?;
            n += 1;
        }
        Ok(n)
    }
}

fn write_json<T: Serialize>(
    dir: &Path,
    name: &str,
    value: &T,
) -> Result<ExportFile, crate::vault::StoreError> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| crate::vault::StoreError::Invalid(e.to_string()))?;
    write_bytes(dir, name, &bytes)
}

fn write_bytes(
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<ExportFile, crate::vault::StoreError> {
    let path = dir.join(name);
    fs::write(&path, bytes)?;
    crate::security::restrict_owner_file(&path);
    Ok(ExportFile {
        path: name.into(),
        sha256: ContentHash::sha256_bytes(bytes).hex,
        bytes: bytes.len() as u64,
    })
}
