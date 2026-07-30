use crate::config::IngestConfig;
use crate::discover::discover_sources;
use crate::jsonl::{file_fingerprint, JsonlReader};
use crate::sqlite_snap::snapshot_sqlite;
use tv_adapters::{registry, AdapterContext, JsonlLine};
use tv_domain::raw::ParseState;
use tv_domain::source::{DiscoveryDecision, IngestStats, RunState, SourceCursor, SourceKind};
use tv_store::Vault;

#[derive(Debug, serde::Serialize)]
pub struct IngestOutcome {
    pub run_id: String,
    pub stats: IngestStats,
    pub sources_processed: usize,
    pub discoveries: Vec<DiscoverySummary>,
    pub errors: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct DiscoverySummary {
    pub path: Option<String>,
    pub decision: String,
    pub reason: String,
    pub provider: Option<String>,
}

pub fn ingest(vault: &mut Vault, cfg: &IngestConfig) -> Result<IngestOutcome, String> {
    let report = discover_sources(cfg);
    vault
        .upsert_installation(&report.installation)
        .map_err(|e| e.to_string())?;

    let mut discoveries = Vec::new();
    for r in &report.results {
        discoveries.push(DiscoverySummary {
            path: r.source.as_ref().map(|s| s.path.display().to_string()),
            decision: format!("{:?}", r.decision).to_ascii_lowercase(),
            reason: r.reason.clone(),
            provider: r.source.as_ref().map(|s| s.provider.clone()),
        });
    }

    let run_id = vault
        .begin_run(&serde_json::to_string(cfg).unwrap())
        .map_err(|e| e.to_string())?;
    let mut total = IngestStats::default();
    let mut errors = Vec::new();
    let mut sources_processed = 0usize;

    let included: Vec<_> = report
        .results
        .into_iter()
        .filter(|r| r.decision == DiscoveryDecision::Included)
        .filter_map(|r| r.source)
        .collect();

    for mut src in included {
        if let Err(e) = vault.upsert_source(&src) {
            errors.push(e.to_string());
            if cfg.fail_fast {
                break;
            }
            continue;
        }

        let adapter = match registry::get(&src.provider) {
            Some(a) => a,
            None => {
                if matches!(src.kind, SourceKind::JsonlFile) {
                    registry::get("reference").unwrap()
                } else if matches!(src.kind, SourceKind::SqliteDb) {
                    registry::get("reference-sqlite").unwrap()
                } else {
                    errors.push(format!("no adapter for provider {}", src.provider));
                    continue;
                }
            }
        };

        let mut cursor = if cfg.force_rescan {
            SourceCursor::start()
        } else {
            vault.get_cursor(&src.id).map_err(|e| e.to_string())?
        };

        if matches!(src.kind, SourceKind::JsonlFile) {
            match file_fingerprint(&src.path) {
                Ok(fp) => {
                    if let Some(prev) = &cursor.content_fingerprint {
                        if prev != &fp {
                            let pos: u64 = cursor.position.parse().unwrap_or(0);
                            let len = std::fs::metadata(&src.path).map(|m| m.len()).unwrap_or(0);
                            if pos > len || prev.split(':').next() != fp.split(':').next() {
                                cursor = SourceCursor {
                                    position: "0".into(),
                                    generation: cursor.generation + 1,
                                    content_fingerprint: Some(fp.clone()),
                                };
                                src.generation = cursor.generation;
                                let _ = vault.upsert_source(&src);
                            } else {
                                cursor.content_fingerprint = Some(fp);
                            }
                        }
                    } else {
                        cursor.content_fingerprint = Some(fp);
                    }
                }
                Err(e) => {
                    errors.push(format!("fingerprint {}: {e}", src.path.display()));
                    continue;
                }
            }
        }

        let snap_path = if matches!(src.kind, SourceKind::SqliteDb) {
            let snap_dir = vault.root.join("snapshots");
            match snapshot_sqlite(&src.path, &snap_dir) {
                Ok(p) => Some(p),
                Err(e) => {
                    errors.push(format!("snapshot {}: {e}", src.path.display()));
                    if cfg.fail_fast {
                        break;
                    }
                    continue;
                }
            }
        } else {
            None
        };

        let read_path = snap_path.as_ref().unwrap_or(&src.path);
        let ctx = AdapterContext {
            installation_id: report.installation.id.clone(),
            source: src.clone(),
            ingest_run_id: run_id.clone(),
            parser_version: adapter.parser_version().to_string(),
            read_path: read_path.clone(),
        };

        if let Ok(fp) = adapter.schema_fingerprint(&ctx) {
            src.schema_fingerprint = Some(fp.clone());
            let _ = vault.upsert_source(&src);
            let _ = vault.record_schema_observation(
                &src.id,
                &src.provider,
                &fp,
                &serde_json::json!({"adapter": adapter.name()}),
            );
        }

        let mut batch_index = 0u32;
        match src.kind {
            SourceKind::JsonlFile => {
                let mut reader = JsonlReader::open(read_path, &cursor, cfg.max_record_bytes)
                    .map_err(|e| e.to_string())?;
                loop {
                    let mut records = Vec::new();
                    let mut emissions = Vec::new();
                    let before = cursor.clone();
                    for _ in 0..cfg.batch_size {
                        match reader.next_record() {
                            Ok(Some(rec)) => {
                                let line = JsonlLine {
                                    byte_start: rec.byte_start,
                                    byte_end: rec.byte_end,
                                    line_bytes: rec.line_bytes.clone(),
                                    content_hash: rec.content_hash.clone(),
                                };
                                match adapter.normalize_jsonl(&ctx, &line) {
                                    Ok((raw, ems)) => {
                                        records.push(raw);
                                        emissions.extend(ems);
                                    }
                                    Err(e) => {
                                        let mut raw = tv_adapters::quarantine_record(
                                            &ctx,
                                            &line,
                                            e.to_string(),
                                        );
                                        raw.parse_state = ParseState::Quarantined;
                                        records.push(raw);
                                    }
                                }
                            }
                            Ok(None) => break,
                            Err(e) => {
                                errors.push(e.to_string());
                                break;
                            }
                        }
                    }
                    if records.is_empty() {
                        break;
                    }
                    cursor.position = reader.position().to_string();
                    match vault.commit_batch(
                        &run_id,
                        &src.id,
                        batch_index,
                        &before,
                        &cursor,
                        &records,
                        &emissions,
                        cfg.inline_threshold,
                    ) {
                        Ok(s) => total.merge(&s),
                        Err(e) => {
                            errors.push(e.to_string());
                            if cfg.fail_fast {
                                break;
                            }
                        }
                    }
                    batch_index += 1;
                }
            }
            SourceKind::SqliteDb => {
                loop {
                    match adapter.read_sqlite_batch(&ctx, &cursor, cfg.batch_size) {
                        Ok((raws, ems, new_cursor)) => {
                            if raws.is_empty() {
                                cursor = new_cursor;
                                break;
                            }
                            match vault.commit_batch(
                                &run_id,
                                &src.id,
                                batch_index,
                                &cursor,
                                &new_cursor,
                                &raws,
                                &ems,
                                cfg.inline_threshold,
                            ) {
                                Ok(s) => total.merge(&s),
                                Err(e) => {
                                    errors.push(e.to_string());
                                    if cfg.fail_fast {
                                        break;
                                    }
                                }
                            }
                            cursor = new_cursor;
                            batch_index += 1;
                            // safety cap
                            if batch_index > 10_000 {
                                errors.push("sqlite batch safety cap reached".into());
                                break;
                            }
                        }
                        Err(e) => {
                            errors.push(e.to_string());
                            break;
                        }
                    }
                }
            }
            _ => {
                errors.push(format!("unsupported kind {:?}", src.kind));
            }
        }

        sources_processed += 1;
    }

    let state = if sources_processed == 0 && !errors.is_empty() {
        RunState::Failed
    } else {
        RunState::Completed
    };
    let err = if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    };
    vault
        .finish_run(&run_id, state, &total, err.as_deref())
        .map_err(|e| e.to_string())?;

    Ok(IngestOutcome {
        run_id,
        stats: total,
        sources_processed,
        discoveries,
        errors,
    })
}
