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

/// Decide whether a fingerprint change is pure append/grow (keep cursor) or a
/// replacement/rewrite (must reset). Parses both v1 (`size:mtime_s:head`) and
/// v2 (`size:mtime_ns:dev:inode:head:tail`) formats.
struct Continuity {
    keep_cursor: bool,
}

fn fingerprint_continuity(
    prev: &str,
    new: &str,
    kind: &SourceKind,
    cursor: &SourceCursor,
) -> Continuity {
    let prev_parts: Vec<&str> = prev.split(':').collect();
    let new_parts: Vec<&str> = new.split(':').collect();
    let prev_size: u64 = prev_parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
    let new_size: u64 = new_parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);

    // Head hash: v1 index 2; v2 index 4
    let prev_head = if prev_parts.len() >= 6 {
        prev_parts.get(4).copied().unwrap_or("")
    } else {
        prev_parts.get(2).copied().unwrap_or("")
    };
    let new_head = if new_parts.len() >= 6 {
        new_parts.get(4).copied().unwrap_or("")
    } else {
        new_parts.get(2).copied().unwrap_or("")
    };

    // Device/inode (v2 only). Missing → treat as unknown (do not block append).
    let prev_dev = if prev_parts.len() >= 6 {
        prev_parts.get(2).copied()
    } else {
        None
    };
    let new_dev = if new_parts.len() >= 6 {
        new_parts.get(2).copied()
    } else {
        None
    };
    let prev_ino = if prev_parts.len() >= 6 {
        prev_parts.get(3).copied()
    } else {
        None
    };
    let new_ino = if new_parts.len() >= 6 {
        new_parts.get(3).copied()
    } else {
        None
    };
    let same_identity = match (prev_dev, new_dev, prev_ino, new_ino) {
        (Some(pd), Some(nd), Some(pi), Some(ni)) => pd == nd && pi == ni,
        _ => true, // legacy fingerprints: identity unknown
    };

    // Tail sample (v2): if size grew but tail of previous region would have
    // changed, v2 head is unchanged only if first 64 bytes match — tail catches
    // mid-file rewrites that keep the head. For pure append, new tail differs
    // (file grew) so we do NOT require tail equality when size increased.
    let _prev_tail = if prev_parts.len() >= 6 {
        prev_parts.get(5).copied()
    } else {
        None
    };

    if !same_identity {
        return Continuity { keep_cursor: false };
    }
    if prev_head != new_head {
        return Continuity { keep_cursor: false };
    }
    if new_size < prev_size {
        // Truncation / rewrite
        return Continuity { keep_cursor: false };
    }
    if new_size == prev_size {
        // Same size + same head + same identity but fp string differs → mtime/tail
        // changed without length change: treat as in-place rewrite, rescan.
        return Continuity { keep_cursor: false };
    }

    // new_size > prev_size, same head, same identity
    match kind {
        SourceKind::JsonlFile => {
            let pos: u64 = cursor.position.parse().unwrap_or(0);
            Continuity {
                keep_cursor: pos <= new_size,
            }
        }
        SourceKind::SqliteDb => Continuity { keep_cursor: true },
        _ => Continuity { keep_cursor: false },
    }
}

pub fn ingest(vault: &mut Vault, cfg: &IngestConfig) -> Result<IngestOutcome, String> {
    // Stable install UUID (independent of root set / order).
    let install_uuid = vault.ensure_install_uuid().map_err(|e| e.to_string())?;
    let mut report = discover_sources(cfg);
    report.installation.id = install_uuid.clone();
    // Discovery-built sources inherit make_installation()'s placeholder id;
    // re-bind every source to the vault-persisted install UUID (FK integrity).
    for r in &mut report.results {
        if let Some(src) = r.source.as_mut() {
            src.installation_id = install_uuid.clone();
        }
    }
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
    let mut sources_failed = 0usize;

    let included: Vec<_> = report
        .results
        .into_iter()
        .filter(|r| r.decision == DiscoveryDecision::Included)
        .filter_map(|r| r.source)
        .collect();

    'sources: for mut src in included {
        if let Err(e) = vault.upsert_source(&src) {
            errors.push(e.to_string());
            sources_failed += 1;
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
                    sources_failed += 1;
                    continue;
                }
            }
        };

        // Always load last *committed* cursor from the vault. Never advance past
        // a failed batch (silent-loss fix).
        let mut cursor = if cfg.force_rescan {
            SourceCursor::start()
        } else {
            vault.get_cursor(&src.id).map_err(|e| e.to_string())?
        };

        // Fingerprint JSONL and SQLite sources. Replacement/rewrite resets generation
        // and cursor so lower rowids / rewritten files are not permanently skipped.
        // Fingerprint v2: size:mtime_ns:dev:inode:head:tail (audit re-P0-3).
        if matches!(src.kind, SourceKind::JsonlFile | SourceKind::SqliteDb) {
            match file_fingerprint(&src.path) {
                Ok(fp) => {
                    if let Some(prev) = &cursor.content_fingerprint {
                        if prev != &fp {
                            let continuity = fingerprint_continuity(prev, &fp, &src.kind, &cursor);
                            if continuity.keep_cursor {
                                cursor.content_fingerprint = Some(fp);
                            } else {
                                // Generation continuity cannot be proved — reset and rescan.
                                let reset_pos = if matches!(src.kind, SourceKind::SqliteDb) {
                                    // Composite HWM cursors: empty JSON object restarts all tables.
                                    if cursor.position.starts_with('{') {
                                        "{}".into()
                                    } else {
                                        "0".into()
                                    }
                                } else {
                                    "0".into()
                                };
                                cursor = SourceCursor {
                                    position: reset_pos,
                                    generation: cursor.generation.saturating_add(1),
                                    content_fingerprint: Some(fp.clone()),
                                };
                                src.generation = cursor.generation;
                                let _ = vault.upsert_source(&src);
                            }
                        }
                    } else {
                        cursor.content_fingerprint = Some(fp);
                    }
                }
                Err(e) => {
                    errors.push(format!("fingerprint {}: {e}", src.path.display()));
                    sources_failed += 1;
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
                    sources_failed += 1;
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
        // Keep generation on the source object so raw coordinates include :gN,
        // and persist so verify can reconcile cursor.generation == source.generation.
        let gen = cursor.generation.max(1);
        if src.generation != gen {
            src.generation = gen;
            let _ = vault.upsert_source(&src);
        }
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
        let mut source_error = false;
        match src.kind {
            SourceKind::JsonlFile => {
                // Re-open reader from committed cursor on every successful batch.
                // On failure: stop this source (do not skip ahead).
                loop {
                    let mut reader = JsonlReader::open(read_path, &cursor, cfg.max_record_bytes)
                        .map_err(|e| e.to_string())?;
                    let mut records = Vec::new();
                    let mut emissions = Vec::new();
                    let before = cursor.clone();
                    let mut proposed = before.clone();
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
                                proposed.position = reader.position().to_string();
                            }
                            Ok(None) => break,
                            Err(e) => {
                                errors.push(e.to_string());
                                source_error = true;
                                break;
                            }
                        }
                    }
                    if records.is_empty() {
                        break;
                    }
                    match vault.commit_batch(
                        &run_id,
                        &src.id,
                        batch_index,
                        &before,
                        &proposed,
                        &records,
                        &emissions,
                        cfg.inline_threshold,
                    ) {
                        Ok(s) => {
                            total.merge(&s);
                            // Only advance after successful commit.
                            cursor = proposed;
                            batch_index += 1;
                        }
                        Err(e) => {
                            errors.push(format!(
                                "source {} batch {} failed (cursor stays at {}): {e}",
                                src.id, batch_index, before.position
                            ));
                            source_error = true;
                            // Do NOT advance cursor; stop this source so range is replayable.
                            break;
                        }
                    }
                }
            }
            SourceKind::SqliteDb => {
                loop {
                    match adapter.read_sqlite_batch(&ctx, &cursor, cfg.batch_size) {
                        Ok((raws, ems, new_cursor)) => {
                            let stage_done = new_cursor.position.starts_with("done")
                                || new_cursor.position == "done:0";
                            // Empty raws may still be a legitimate stage transition
                            // (e.g. session→message). Commit cursor-only advances.
                            if raws.is_empty() {
                                if new_cursor.position != cursor.position {
                                    match vault.commit_batch(
                                        &run_id,
                                        &src.id,
                                        batch_index,
                                        &cursor,
                                        &new_cursor,
                                        &[],
                                        &[],
                                        cfg.inline_threshold,
                                    ) {
                                        Ok(s) => {
                                            total.merge(&s);
                                            cursor = new_cursor;
                                            batch_index += 1;
                                        }
                                        Err(e) => {
                                            errors.push(format!(
                                                "source {} cursor-only stage commit failed (cursor stays at {}): {e}",
                                                src.id, cursor.position
                                            ));
                                            source_error = true;
                                            break;
                                        }
                                    }
                                    if stage_done {
                                        break;
                                    }
                                    continue;
                                }
                                // True EOF: no unpaid work and no cursor motion.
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
                                Ok(s) => {
                                    total.merge(&s);
                                    cursor = new_cursor;
                                    batch_index += 1;
                                }
                                Err(e) => {
                                    errors.push(format!(
                                        "source {} batch {} failed (cursor stays at {}): {e}",
                                        src.id, batch_index, cursor.position
                                    ));
                                    source_error = true;
                                    // Do NOT assign cursor = new_cursor on failure.
                                    break;
                                }
                            }
                            if batch_index > 10_000 {
                                errors.push("sqlite batch safety cap reached".into());
                                source_error = true;
                                break;
                            }
                        }
                        Err(e) => {
                            errors.push(e.to_string());
                            source_error = true;
                            break;
                        }
                    }
                }
            }
            _ => {
                errors.push(format!("unsupported kind {:?}", src.kind));
                source_error = true;
            }
        }

        if source_error {
            sources_failed += 1;
            if cfg.fail_fast {
                break 'sources;
            }
            // Continue with other sources only — not later ranges of this source.
            continue;
        }
        sources_processed += 1;
    }

    let state = if sources_processed == 0 && (!errors.is_empty() || sources_failed > 0) {
        RunState::Failed
    } else if sources_failed > 0 || !errors.is_empty() {
        RunState::CompletedWithErrors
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
