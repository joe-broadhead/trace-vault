use crate::config::IngestConfig;
use crate::discover::discover_sources;
use crate::jsonl::{file_fingerprint, JsonlReader};
use crate::sqlite_snap::{
    cleanup_snapshot, compose_content_fingerprint, compose_fp_full, extract_tag,
    hwm_sample_mutated, scavenge_stale_snapshots, snapshot_sqlite, split_content_fingerprint,
    sqlite_hwm_content_parts, sqlite_observation_manifest, sqlite_store_fingerprint,
};
use tv_adapters::{registry, AdapterContext, JsonlLine};
use tv_domain::raw::ParseState;
use tv_domain::source::{DiscoveryDecision, IngestStats, RunState, SourceCursor, SourceKind};
use tv_store::Vault;

/// Removes a decoded dsh snapshot when this source's loop body ends, including
/// a `?` return. The plaintext must not outlive the ingest call.
struct ZstdSnapshot(std::path::PathBuf);

impl ZstdSnapshot {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ZstdSnapshot {
    fn drop(&mut self) {
        cleanup_snapshot(&self.0);
    }
}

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

impl IngestOutcome {
    /// Included, skipped, and rejected discovery rows for this pass.
    pub fn discovery_counts(&self) -> (u64, u64, u64) {
        let mut included = 0u64;
        let mut skipped = 0u64;
        let mut rejected = 0u64;
        for row in &self.discoveries {
            match row.decision.as_str() {
                "included" => included += 1,
                "skipped" => skipped += 1,
                "rejected" => rejected += 1,
                _ => {}
            }
        }
        (included, skipped, rejected)
    }

    /// Files were seen and every one was skipped. An empty root is not this:
    /// a provider with no files still has a clean pass.
    pub fn sources_all_skipped(&self) -> bool {
        let (included, skipped, _) = self.discovery_counts();
        included == 0 && skipped > 0
    }
}

/// Decide whether a fingerprint change is pure append/grow (`true` → keep
/// cursor) or a replacement/rewrite (`false` → reset). Parses both v1
/// (`size:mtime_s:head`) and v2 (`size:mtime_ns:dev:inode:head:tail`) formats.
fn fingerprint_continuity(prev: &str, new: &str, kind: &SourceKind, cursor: &SourceCursor) -> bool {
    // Strip optional `#rs:…` row-sample suffix before comparing file identity.
    let (prev, _) = split_content_fingerprint(prev);
    let (new, _) = split_content_fingerprint(new);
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

    if !same_identity {
        return false;
    }
    if prev_head != new_head {
        return false;
    }
    if new_size < prev_size {
        return false;
    }
    if new_size == prev_size {
        // Same size + same head + same identity but fp string differs → mtime/tail
        // changed without length change: treat as in-place rewrite, rescan.
        return false;
    }

    // new_size > prev_size, same head, same identity
    match kind {
        SourceKind::JsonlFile => {
            let pos: u64 = cursor.position.parse().unwrap_or(0);
            pos <= new_size
        }
        SourceKind::SqliteDb => true,
    }
}

fn sqlite_reset_position(cursor: &SourceCursor) -> String {
    if cursor.position.starts_with('{') {
        "{}".into()
    } else {
        "0".into()
    }
}

/// File identity used for append-vs-rewrite. The `|wal:…` suffix is not part
/// of that decision: a WAL-only change must keep the cursor and still be read.
fn file_identity(file_part: &str) -> &str {
    file_part
        .split_once('|')
        .map(|(main, _)| main)
        .unwrap_or(file_part)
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
    // Enrolled passes still ingest files, but must not union those roots into
    // known_roots or rewrite an existing observational fingerprint.
    let upserted = if cfg.record_roots {
        vault.upsert_installation(&report.installation)
    } else {
        vault.upsert_installation_preserving_roots(&report.installation)
    };
    upserted.map_err(|e| e.to_string())?;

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
        // Resolve authoritative source id before cursor/provenance (audit re-P1-1).
        match vault.upsert_source(&src) {
            Ok(id) => {
                src.id = id;
            }
            Err(e) => {
                errors.push(e.to_string());
                sources_failed += 1;
                if cfg.fail_fast {
                    break;
                }
                continue;
            }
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

        // dsh logs are concatenated zstd frames. Decode complete frames once and
        // read that plaintext so cursors stay byte offsets into JSONL.
        let zstd_snap =
            if src.kind == SourceKind::JsonlFile && crate::zstd_jsonl::is_zstd_jsonl(&src.path) {
                let snap_dir = vault.root.join("snapshots");
                scavenge_stale_snapshots(&snap_dir);
                match crate::zstd_jsonl::snapshot_zstd_jsonl(&src.path, &snap_dir) {
                    Ok(path) => Some(ZstdSnapshot(path)),
                    Err(e) => {
                        errors.push(format!("zstd snapshot {}: {e}", src.path.display()));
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
        let jsonl_path = zstd_snap
            .as_ref()
            .map(|snap| snap.path().to_path_buf())
            .unwrap_or_else(|| src.path.clone());

        // Always load last *committed* cursor from the vault. Never advance past
        // a failed batch (silent-loss fix).
        let mut cursor = if cfg.force_rescan {
            SourceCursor::start()
        } else {
            vault.get_cursor(&src.id).map_err(|e| e.to_string())?
        };

        // Capture prior session tag BEFORE rebuilding fingerprint (audit re-P1-2).
        let prior_sess = cursor
            .content_fingerprint
            .as_deref()
            .and_then(|fp| extract_tag(fp, "sess"));
        if let Some(ref sess) = prior_sess {
            let sk = format!("{}:{}", src.id, src.path.display());
            tv_adapters::providers::common::remember_file_session(&sk, sess);
        }

        // File identity fingerprint from the live path (size/mtime/inode/head/tail).
        // SQLite HWM row samples MUST come from the snapshot we actually ingest
        // (audit re-P0-1: never sample live path after snapshot).
        let mut file_fp_opt: Option<String> = None;
        // Captured for the JSONL boundary-digest decision below, and reused to
        // avoid re-reading the consumed prefix when the file is unchanged.
        let prev_fp_full = cursor.content_fingerprint.clone().unwrap_or_default();
        let mut jsonl_fp_unchanged = false;
        let mut source_reset = false;
        if matches!(src.kind, SourceKind::JsonlFile | SourceKind::SqliteDb) {
            let fingerprinted = if matches!(src.kind, SourceKind::SqliteDb) {
                sqlite_store_fingerprint(&src.path).map_err(|err| err.to_string())
            } else {
                file_fingerprint(&src.path).map_err(|err| err.to_string())
            };
            match fingerprinted {
                Ok(file_fp) => {
                    let (prev_file, _) = split_content_fingerprint(&prev_fp_full);
                    // WAL growth is not a main-file rewrite. Reset only when
                    // the main identity changed in a non-append way.
                    let prev_ident = file_identity(prev_file);
                    let new_ident = file_identity(&file_fp);
                    let mut reset = false;
                    let zstd_cursor = SourceCursor {
                        position: "0".into(),
                        generation: cursor.generation,
                        content_fingerprint: None,
                    };
                    // A zstd cursor is a plaintext offset. Comparing it with the
                    // compressed size resets a healthy append.
                    let continuity_cursor = if crate::zstd_jsonl::is_zstd_jsonl(&src.path) {
                        &zstd_cursor
                    } else {
                        &cursor
                    };
                    if !prev_ident.is_empty()
                        && prev_ident != new_ident
                        && !fingerprint_continuity(
                            prev_ident,
                            new_ident,
                            &src.kind,
                            continuity_cursor,
                        )
                    {
                        reset = true;
                    }
                    // JSONL append-only: full consumed-prefix commitment (audit
                    // re-P0-4). v3 root covers every byte in [0, cursor); a
                    // mismatch forces a generation reset. Legacy non-v3 cb tags
                    // force a one-time reset to rebind to v3.
                    //
                    // The prefix digest re-reads the whole consumed prefix, so it
                    // only runs when the file fingerprint actually changed: an
                    // identical fingerprint (size/mtime/dev/ino/head/tail) cannot
                    // hide a consumed-prefix rewrite, and skipping it keeps a
                    // no-op refresh cheap on large histories.
                    let file_changed = prev_ident.is_empty() || prev_ident != new_ident;
                    if !reset && matches!(src.kind, SourceKind::JsonlFile) {
                        if let Some(prev_cb) = extract_tag(&prev_fp_full, "cb") {
                            let pos: u64 = cursor.position.parse().unwrap_or(0);
                            if pos > 0 {
                                if !prev_cb.starts_with("v3:") {
                                    // Upgrade path: rebind to full prefix commitment.
                                    reset = true;
                                } else if file_changed {
                                    match crate::jsonl::cursor_boundary_digest(&jsonl_path, pos) {
                                        Ok(now_cb) if !now_cb.is_empty() && now_cb != prev_cb => {
                                            reset = true;
                                        }
                                        Err(_) => {
                                            reset = true;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    source_reset = reset;
                    jsonl_fp_unchanged = !prev_ident.is_empty() && prev_ident == new_ident;
                    if reset {
                        let reset_pos = if matches!(src.kind, SourceKind::SqliteDb) {
                            sqlite_reset_position(&cursor)
                        } else {
                            "0".into()
                        };
                        cursor = SourceCursor {
                            position: reset_pos,
                            generation: cursor.generation.saturating_add(1),
                            content_fingerprint: Some(compose_content_fingerprint(&file_fp, "")),
                        };
                        src.generation = cursor.generation;
                        let _ = vault.upsert_source(&src);
                    }
                    file_fp_opt = Some(file_fp);
                }
                Err(e) => {
                    errors.push(format!("fingerprint {}: {e}", src.path.display()));
                    sources_failed += 1;
                    continue;
                }
            }
        }

        // Skip the snapshot only after a clean source wrote `#sq:1` and the
        // stored file part, including the WAL sidecar, still matches. A
        // composite HWM is not terminal, so the cursor position is not a
        // "done" signal. A kill mid-batch never writes the tag.
        let sqlite_settled_skip = matches!(src.kind, SourceKind::SqliteDb)
            && !cfg.force_rescan
            && !source_reset
            && file_fp_opt.as_ref().is_some_and(|file_fp| {
                let (prev_file, _) = split_content_fingerprint(&prev_fp_full);
                !prev_file.is_empty()
                    && prev_file == file_fp
                    && extract_tag(&prev_fp_full, "sq").as_deref() == Some("1")
            });
        if sqlite_settled_skip {
            sources_processed += 1;
            continue;
        }

        // Snapshot first, then sample HWM content exclusively from the snapshot.
        let snap_path = if matches!(src.kind, SourceKind::SqliteDb) {
            let snap_dir = vault.root.join("snapshots");
            // Scavenge stale snapshots from prior crashes (audit P1-7).
            scavenge_stale_snapshots(&snap_dir);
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

        // Mutable SQLite sample from SNAPSHOT only (audit re-P0-1).
        if let (Some(snap), Some(file_fp)) = (snap_path.as_ref(), file_fp_opt.as_ref()) {
            let prev_rs = cursor
                .content_fingerprint
                .as_deref()
                .and_then(|fp| extract_tag(fp, "rs"));
            match sqlite_hwm_content_parts(snap, &cursor.position) {
                Ok(s) => {
                    if let Some(prev) = prev_rs {
                        if hwm_sample_mutated(&prev, &s) {
                            cursor = SourceCursor {
                                position: sqlite_reset_position(&cursor),
                                generation: cursor.generation.saturating_add(1),
                                content_fingerprint: Some(compose_content_fingerprint(file_fp, "")),
                            };
                            src.generation = cursor.generation;
                            let _ = vault.upsert_source(&src);
                        } else {
                            cursor.content_fingerprint =
                                Some(compose_content_fingerprint(file_fp, &s));
                        }
                    } else {
                        cursor.content_fingerprint = Some(compose_content_fingerprint(file_fp, &s));
                    }
                }
                Err(e) => {
                    // Cannot establish mutation state → conservative rescan.
                    errors.push(format!("hwm sample (snapshot) {}: {e}", snap.display()));
                    cursor = SourceCursor {
                        position: sqlite_reset_position(&cursor),
                        generation: cursor.generation.saturating_add(1),
                        content_fingerprint: Some(compose_content_fingerprint(file_fp, "")),
                    };
                    src.generation = cursor.generation;
                    let _ = vault.upsert_source(&src);
                }
            }
        } else if let Some(file_fp) = &file_fp_opt {
            // JSONL: attach multi-window boundary digest; keep prior session tag.
            let pos: u64 = cursor.position.parse().unwrap_or(0);
            // When the file is byte-identical and this source was not reset, the
            // stored digest is still valid — reuse it. Recomputing re-reads the
            // entire consumed prefix on every pass (seconds on large files).
            let cb = if !source_reset && jsonl_fp_unchanged {
                extract_tag(&prev_fp_full, "cb").unwrap_or_else(|| {
                    crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).unwrap_or_default()
                })
            } else {
                crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).unwrap_or_default()
            };
            let sess = prior_sess.clone().unwrap_or_default();
            cursor.content_fingerprint = Some(compose_fp_full(file_fp, "", &cb, &sess));
        }

        let read_path = snap_path.as_ref().unwrap_or(&jsonl_path);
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
                    match vault.commit_batch_with_opts(
                        &run_id,
                        &src.id,
                        batch_index,
                        &before,
                        &proposed,
                        &records,
                        &emissions,
                        cfg.inline_threshold,
                        cfg.force_rescan,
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
                                    match vault.commit_batch_with_opts(
                                        &run_id,
                                        &src.id,
                                        batch_index,
                                        &cursor,
                                        &new_cursor,
                                        &[],
                                        &[],
                                        cfg.inline_threshold,
                                        cfg.force_rescan,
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
                            match vault.commit_batch_with_opts(
                                &run_id,
                                &src.id,
                                batch_index,
                                &cursor,
                                &new_cursor,
                                &raws,
                                &ems,
                                cfg.inline_threshold,
                                cfg.force_rescan,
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
        }

        // Persist fingerprint / session context from the exact snapshot (or JSONL path)
        // that was ingested — never re-sample the live SQLite path (audit re-P0-1).
        if !source_error {
            let file_fp = cursor
                .content_fingerprint
                .as_deref()
                .map(split_content_fingerprint)
                .map(|(f, _)| f.to_string())
                .or(file_fp_opt.clone())
                .unwrap_or_default();
            if !file_fp.is_empty() {
                let row_parts = if let Some(ref snap) = snap_path {
                    sqlite_hwm_content_parts(snap, &cursor.position).unwrap_or_default()
                } else {
                    String::new()
                };
                let cb = if matches!(src.kind, SourceKind::JsonlFile) {
                    let pos: u64 = cursor.position.parse().unwrap_or(0);
                    crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).unwrap_or_default()
                } else {
                    String::new()
                };
                let sk = format!("{}:{}", src.id, src.path.display());
                let sess =
                    tv_adapters::providers::common::recall_file_session(&sk).unwrap_or_default();
                let mut composed = compose_fp_full(&file_fp, &row_parts, &cb, &sess);
                // Settled only after this clean source. The tag is absent when
                // the process dies inside the read loop.
                if matches!(src.kind, SourceKind::SqliteDb) {
                    composed.push_str("#sq:1");
                }
                if cursor.content_fingerprint.as_deref() != Some(composed.as_str()) {
                    let mut after = cursor.clone();
                    after.content_fingerprint = Some(composed);
                    let _ = vault.commit_batch_with_opts(
                        &run_id,
                        &src.id,
                        batch_index,
                        &cursor,
                        &after,
                        &[],
                        &[],
                        cfg.inline_threshold,
                        cfg.force_rescan,
                    );
                    cursor = after;
                }
            }
            // Source observation manifest for restore-grade accounting (audit re-P0-3).
            let gen = cursor.generation.max(1);
            let gen_suffix = format!("%:g{gen}");
            let raw_count: i64 = vault
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM raw_records WHERE source_id=?1 AND coordinate LIKE ?2",
                    rusqlite::params![&src.id, &gen_suffix],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            // Exact coordinate set for this generation (cap for oversized sources).
            let mut coords: Vec<String> = {
                let mut stmt = vault
                    .conn()
                    .prepare(
                        "SELECT coordinate FROM raw_records
                         WHERE source_id=?1 AND coordinate LIKE ?2
                         ORDER BY coordinate LIMIT 50000",
                    )
                    .ok();
                if let Some(ref mut s) = stmt {
                    s.query_map(rusqlite::params![&src.id, &gen_suffix], |r| r.get(0))
                        .ok()
                        .map(|rows| rows.filter_map(|x| x.ok()).collect())
                        .unwrap_or_default()
                } else {
                    vec![]
                }
            };
            let coords_truncated = coords.len() >= 50000;
            let coords_hash = {
                use tv_domain::hash::ContentHash;
                coords.sort();
                ContentHash::sha256_bytes(coords.join("\n").as_bytes()).hex
            };
            let manifest = if let Some(ref snap) = snap_path {
                let mut m = sqlite_observation_manifest(snap, &cursor.position, gen)
                    .unwrap_or_else(|_| {
                        serde_json::json!({
                            "kind": "sqlite",
                            "generation": gen,
                            "position": cursor.position,
                        })
                    });
                if let Some(obj) = m.as_object_mut() {
                    obj.insert("raw_count".into(), serde_json::json!(raw_count));
                    obj.insert("file_fp".into(), serde_json::json!(file_fp_opt.clone()));
                    obj.insert("coordinates_hash".into(), serde_json::json!(coords_hash));
                    obj.insert(
                        "coordinates_truncated".into(),
                        serde_json::json!(coords_truncated),
                    );
                    if !coords_truncated && coords.len() <= 2000 {
                        obj.insert("coordinates".into(), serde_json::json!(coords));
                    }
                }
                m
            } else {
                let pos: u64 = cursor.position.parse().unwrap_or(0);
                serde_json::json!({
                    "kind": "jsonl",
                    "generation": gen,
                    "cursor_byte": pos,
                    "raw_count": raw_count,
                    "file_fp": file_fp_opt,
                    "boundary": crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).ok(),
                    "coordinates_hash": coords_hash,
                    "coordinates_truncated": coords_truncated,
                    "coordinates": if !coords_truncated && coords.len() <= 2000 {
                        serde_json::json!(coords)
                    } else {
                        serde_json::Value::Null
                    },
                })
            };
            let kind = match src.kind {
                SourceKind::SqliteDb => "sqlite",
                _ => "jsonl",
            };
            let _ = vault.record_source_observation_manifest(
                &src.id,
                cursor.generation.max(1),
                kind,
                &manifest,
            );
        }
        if let Some(ref snap) = snap_path {
            cleanup_snapshot(snap);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite_snap::{reset_snapshot_calls, snapshot_calls};
    use rusqlite::Connection;

    fn events_db(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("events.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE events (id TEXT, type TEXT, payload TEXT);
             INSERT INTO events (id, type, payload) VALUES ('1','event','{\"n\":1}');",
        )
        .unwrap();
        drop(conn);
        path
    }

    fn ingest_dir(vault: &mut Vault, dir: &std::path::Path, force_rescan: bool) -> IngestOutcome {
        let cfg = IngestConfig {
            roots: vec![dir.to_path_buf()],
            force_rescan,
            ..IngestConfig::default()
        };
        ingest(vault, &cfg).unwrap()
    }

    fn cursor_fp(vault: &Vault) -> (String, String) {
        vault
            .conn()
            .query_row(
                "SELECT position, content_fingerprint FROM source_cursors",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn unchanged_sqlite_skips_snapshot_until_wal_or_unset_tag() {
        let store = tempfile::tempdir().unwrap();
        let db = events_db(store.path());
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        reset_snapshot_calls();

        let first = ingest_dir(&mut vault, store.path(), false);
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert!(first.stats.inserted > 0, "first pass inserted nothing");
        assert_eq!(first.sources_processed, 1);
        assert_eq!(snapshot_calls(), 1);
        let (position, fp) = cursor_fp(&vault);
        assert!(!position.starts_with("done"), "{position}");
        assert!(fp.contains("|wal:0"), "{fp}");
        assert!(fp.contains("#sq:1"), "{fp}");

        let second = ingest_dir(&mut vault, store.path(), false);
        assert!(second.errors.is_empty(), "{:?}", second.errors);
        assert_eq!(second.stats.inserted, 0);
        assert_eq!(second.sources_processed, 1);
        assert_eq!(
            snapshot_calls(),
            1,
            "settled unchanged source opened sqlite"
        );

        vault
            .conn()
            .execute(
                "UPDATE source_cursors SET content_fingerprint = replace(content_fingerprint, '#sq:1', '')",
                [],
            )
            .unwrap();
        let partial = ingest_dir(&mut vault, store.path(), false);
        assert!(partial.errors.is_empty(), "{:?}", partial.errors);
        assert_eq!(
            snapshot_calls(),
            2,
            "a cursor without the settled tag must re-snapshot"
        );
        let (_, restored) = cursor_fp(&vault);
        assert!(restored.contains("#sq:1"), "{restored}");

        let again = ingest_dir(&mut vault, store.path(), false);
        assert_eq!(again.stats.inserted, 0);
        assert_eq!(snapshot_calls(), 2);

        let conn = Connection::open(&db).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute(
            "INSERT INTO events (id, type, payload) VALUES ('2','event','{\"n\":2}')",
            [],
        )
        .unwrap();
        drop(conn);
        let grown = ingest_dir(&mut vault, store.path(), false);
        assert!(grown.errors.is_empty(), "{:?}", grown.errors);
        assert!(
            grown.stats.inserted >= 1,
            "WAL or checkpoint row was dropped"
        );
        assert!(
            snapshot_calls() > 2,
            "changed sqlite sidecar or main file was skipped"
        );
        let after_grow = snapshot_calls();

        let settled = ingest_dir(&mut vault, store.path(), false);
        assert_eq!(settled.stats.inserted, 0);
        assert_eq!(snapshot_calls(), after_grow);

        let forced = ingest_dir(&mut vault, store.path(), true);
        assert!(forced.errors.is_empty(), "{:?}", forced.errors);
        assert!(snapshot_calls() > after_grow, "force_rescan must snapshot");
    }
}
