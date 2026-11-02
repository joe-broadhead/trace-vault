//! The ingest pass: discover, read each source from its cursor, and commit
//! batches with their cursors.

use crate::config::IngestConfig;
use crate::discover::{discover_sources, WALK_ROOT_REFUSED};
use crate::jsonl::{file_fingerprint, JsonlItem, JsonlReader};
use crate::sqlite_rows::{
    changed_runs, revisit_position, row_versions, scan_table, RowVersion, TableScan,
};
use crate::sqlite_snap::{
    cleanup_snapshot, compose_fp_full, cursor_tables, extract_tag, fingerprint_file_part,
    scavenge_stale_snapshots, snapshot_sqlite, sqlite_file_replaced, sqlite_observation_manifest,
    sqlite_store_fingerprint,
};
use tv_adapters::providers::common::{first_user_seen, set_first_user_seen};
use tv_adapters::sdk::Adapter;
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
    /// Files skipped because no provider claims them. They are ingested only
    /// with `include_unrecognized`.
    pub unrecognized: u64,
    pub errors: Vec<String>,
    /// SQLite sources that used this pass's batch budget before reaching the
    /// end of their snapshot. Everything read is committed, and the next pass
    /// continues from the committed cursor. This is progress, not an error.
    pub partial: Vec<String>,
}

/// Most batches one SQLite source commits in a pass. A large first ingest
/// spans several passes instead of holding the vault lock until it is done.
pub const MAX_BATCHES_PER_PASS: u32 = 10_000;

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
    // Strip optional `#…` tags before comparing file identity.
    let prev = fingerprint_file_part(prev);
    let new = fingerprint_file_part(new);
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

/// Replace (or append) the `#tag:value` segment of a stored fingerprint.
fn set_tag(fp: &str, tag: &str, value: &str) -> String {
    let needle = format!("#{tag}:");
    let mut out = match fp.split_once(&needle) {
        Some((head, rest)) => {
            let tail = rest.find('#').map(|i| &rest[i..]).unwrap_or("");
            format!("{head}{tail}")
        }
        None => fp.to_string(),
    };
    out.push_str(&needle);
    out.push_str(value);
    out
}

/// `1` once the source's first user-authored message was read. Persisted as
/// `#hu:` so a resumed read cannot treat a later message as the first.
fn first_user_flag(source_key: &str) -> &'static str {
    if first_user_seen(source_key) {
        "1"
    } else {
        "0"
    }
}

/// Longest JSONL line read into memory for this adapter.
fn record_limit(cfg: &IngestConfig, adapter: &dyn Adapter) -> usize {
    match cfg.max_record_bytes {
        0 => usize::try_from(adapter.capabilities().max_record_bytes).unwrap_or(usize::MAX),
        n => n,
    }
}

#[cfg(test)]
thread_local! {
    static FAIL_OPEN: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn open_reader(
    path: &std::path::Path,
    cursor: &SourceCursor,
    max_record_bytes: usize,
) -> Result<JsonlReader, crate::jsonl::JsonlError> {
    #[cfg(test)]
    if FAIL_OPEN.with(|slot| slot.borrow().as_deref() == Some(path)) {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
    }
    JsonlReader::open(path, cursor, max_record_bytes)
}

/// A `v3:{pos}:…` prefix digest is valid only for the position it covers.
fn boundary_covers(cb: &str, pos: u64) -> bool {
    if pos == 0 {
        return cb.is_empty();
    }
    cb.strip_prefix("v3:")
        .and_then(|rest| rest.split(':').next())
        .and_then(|p| p.parse::<u64>().ok())
        == Some(pos)
}

/// Run one ingest pass over `cfg.roots` into `vault`, which must be a writer.
///
/// Each source is read from its cursor and committed in batches, each atomic
/// with its cursor. A failing source is reported in
/// [`IngestOutcome::errors`] and the others still run (unless
/// `cfg.fail_fast`). The derived projections are not rebuilt here.
pub fn ingest(vault: &mut Vault, cfg: &IngestConfig) -> Result<IngestOutcome, String> {
    ingest_within(vault, cfg, MAX_BATCHES_PER_PASS)
}

/// [`ingest`] with an explicit per-source batch budget for SQLite sources.
fn ingest_within(
    vault: &mut Vault,
    cfg: &IngestConfig,
    batch_budget: u32,
) -> Result<IngestOutcome, String> {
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

    let unrecognized = report.unrecognized();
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
    // A refused walk root read nothing; say so instead of reporting a clean pass.
    let mut errors: Vec<String> = report
        .results
        .iter()
        .filter(|r| r.reason.starts_with(WALK_ROOT_REFUSED))
        .map(|r| r.reason.clone())
        .collect();
    let mut partial = Vec::new();
    let mut sources_processed = 0usize;
    let mut sources_failed = 0usize;

    let included: Vec<_> = report
        .results
        .into_iter()
        .filter(|r| r.decision == DiscoveryDecision::Included)
        .filter_map(|r| r.source)
        .collect();

    'sources: for mut src in included {
        // Resolve the authoritative source id before cursor/provenance: a source
        // stored earlier under another id keeps it, and with it its cursor.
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

        // Discovery names a registered provider, or `reference` only when
        // unrecognized files were opted in.
        let Some(adapter) = registry::get(&src.provider) else {
            errors.push(format!("no adapter for provider {}", src.provider));
            sources_failed += 1;
            continue;
        };

        // Always load last *committed* cursor from the vault. Never advance past
        // a failed batch (silent-loss fix).
        let mut cursor = if cfg.force_rescan {
            SourceCursor::start()
        } else {
            match vault.get_cursor(&src.id) {
                Ok(cursor) => cursor,
                Err(e) => {
                    errors.push(format!("cursor {}: {e}", src.path.display()));
                    sources_failed += 1;
                    if cfg.fail_fast {
                        break;
                    }
                    continue;
                }
            }
        };
        let loaded_generation = cursor.generation.max(1);
        // `upsert_source` above wrote discovery's generation. Put the cursor's
        // back now, so a source that is skipped or stops early below still
        // matches its cursor in verify.
        if src.generation != loaded_generation {
            src.generation = loaded_generation;
            let _ = vault.upsert_source(&src);
        }

        // A JSONL source whose file identity is unchanged since a clean pass
        // has nothing new. Skip it before decoding or hashing anything, as the
        // SQLite settled skip below does. A kill mid-source never writes `#sq:1`.
        if src.kind == SourceKind::JsonlFile && !cfg.force_rescan {
            let prev = cursor.content_fingerprint.as_deref().unwrap_or("");
            let prev_file = fingerprint_file_part(prev);
            let settled = extract_tag(prev, "sq").as_deref() == Some("1")
                && !prev_file.is_empty()
                && file_fingerprint(&src.path).is_ok_and(|fp| fp == prev_file);
            if settled {
                // `upsert_source` above cleared the schema fingerprint.
                let ctx = AdapterContext {
                    installation_id: report.installation.id.clone(),
                    source: src.clone(),
                    ingest_run_id: run_id.clone(),
                    parser_version: adapter.parser_version().to_string(),
                    read_path: src.path.clone(),
                };
                src.schema_fingerprint = adapter.schema_fingerprint(&ctx).ok();
                let _ = vault.upsert_source(&src);
                sources_processed += 1;
                continue;
            }
        }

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

        // Capture the prior session tag BEFORE rebuilding the fingerprint, so
        // lines appended after a session's first line still find their session.
        let prior_sess = cursor
            .content_fingerprint
            .as_deref()
            .and_then(|fp| extract_tag(fp, "sess"));
        if let Some(ref sess) = prior_sess {
            let sk = format!("{}:{}", src.id, src.path.display());
            tv_adapters::providers::common::remember_file_session(&sk, sess);
        }

        // File identity fingerprint from the live path (size/mtime/inode/head/tail).
        // SQLite HWM row samples MUST come from the snapshot we actually ingest:
        // the live file may have changed since the snapshot was taken.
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
                    let prev_file = fingerprint_file_part(&prev_fp_full);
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
                    if !prev_ident.is_empty() && prev_ident != new_ident {
                        // A SQLite rewrite in place keeps its rowids; row
                        // versions find what changed. Only a new file or a
                        // shrink starts a new generation.
                        reset = if matches!(src.kind, SourceKind::SqliteDb) {
                            sqlite_file_replaced(prev_ident, new_ident)
                        } else {
                            !fingerprint_continuity(
                                prev_ident,
                                new_ident,
                                &src.kind,
                                continuity_cursor,
                            )
                        };
                    }
                    // JSONL append-only: full consumed-prefix commitment.
                    // The v3 root covers every byte in [0, cursor); a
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
                            content_fingerprint: Some(file_fp.clone()),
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
                let prev_file = fingerprint_file_part(&prev_fp_full);
                !prev_file.is_empty()
                    && prev_file == file_fp
                    && extract_tag(&prev_fp_full, "sq").as_deref() == Some("1")
            });
        if sqlite_settled_skip {
            // `upsert_source` above cleared the schema fingerprint. The live
            // store is read only through a snapshot, and this pass takes none,
            // so it comes back from the newest record read from this source.
            src.schema_fingerprint = committed_schema_fingerprint(vault, &src.id);
            let _ = vault.upsert_source(&src);
            sources_processed += 1;
            continue;
        }

        // Snapshot first, then sample HWM content exclusively from the snapshot.
        let snap_path = if matches!(src.kind, SourceKind::SqliteDb) {
            let snap_dir = vault.root.join("snapshots");
            // Scavenge snapshots a crashed earlier run left behind: each is a
            // plaintext copy of the agent's database.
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

        // Row versions come from the SNAPSHOT only, never the live file. Rows
        // whose version moved are re-read after the new rows; a table whose id
        // space the provider reset starts a new generation.
        let mut scans: Vec<TableScan> = Vec::new();
        let mut snap_conn: Option<rusqlite::Connection> = None;
        if let (Some(snap), Some(file_fp)) = (snap_path.as_ref(), file_fp_opt.as_ref()) {
            let scanned = open_snapshot(snap).and_then(|conn| {
                let found = scan_changed_rows(
                    vault,
                    &src.id,
                    cursor.generation.max(1),
                    &conn,
                    &cursor.position,
                )?;
                Ok((conn, found))
            });
            match scanned {
                Ok((conn, found)) => {
                    if found.iter().any(|t| t.id_space_reset) {
                        cursor = SourceCursor {
                            position: sqlite_reset_position(&cursor),
                            generation: cursor.generation.saturating_add(1),
                            content_fingerprint: Some(file_fp.clone()),
                        };
                        src.generation = cursor.generation;
                        let _ = vault.upsert_source(&src);
                    } else {
                        cursor.content_fingerprint = Some(file_fp.clone());
                        scans = found;
                    }
                    snap_conn = Some(conn);
                }
                Err(e) => {
                    errors.push(format!("row versions {}: {e}", src.path.display()));
                    cleanup_snapshot(snap);
                    sources_failed += 1;
                    if cfg.fail_fast {
                        break;
                    }
                    continue;
                }
            }
        } else if let Some(file_fp) = &file_fp_opt {
            // JSONL: attach multi-window boundary digest; keep prior session tag.
            let pos: u64 = cursor.position.parse().unwrap_or(0);
            // When the file is byte-identical and this source was not reset, the
            // stored digest is still valid — reuse it. Recomputing re-reads the
            // entire consumed prefix on every pass (seconds on large files).
            let cb = match extract_tag(&prev_fp_full, "cb") {
                Some(cb) if !source_reset && jsonl_fp_unchanged && boundary_covers(&cb, pos) => cb,
                _ => crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).unwrap_or_default(),
            };
            let sess = prior_sess.clone().unwrap_or_default();
            // A handoff marker counts only on the first user-authored message in
            // the source. A read from byte 0 starts fresh. A resumed read keeps
            // the persisted flag; a cursor written before the flag existed is
            // treated as past it, so a later message cannot become a seed.
            let sk = format!("{}:{}", src.id, src.path.display());
            let seen = pos > 0 && extract_tag(&prev_fp_full, "hu").as_deref() != Some("0");
            set_first_user_seen(&sk, seen);
            let fp = compose_fp_full(file_fp, &cb, &sess);
            cursor.content_fingerprint = Some(set_tag(&fp, "hu", first_user_flag(&sk)));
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
        }

        let mut batch_index = 0u32;
        let mut source_error = false;
        let mut budget_spent = false;
        match src.kind {
            SourceKind::JsonlFile => {
                let sk = format!("{}:{}", src.id, src.path.display());
                let max_record_bytes = record_limit(cfg, adapter);
                // Re-open reader from committed cursor on every successful batch.
                // On failure: stop this source (do not skip ahead).
                loop {
                    let mut reader = match open_reader(read_path, &cursor, max_record_bytes) {
                        Ok(reader) => reader,
                        Err(e) => {
                            errors.push(format!("open {}: {e}", src.path.display()));
                            source_error = true;
                            break;
                        }
                    };
                    let mut records = Vec::new();
                    let mut emissions = Vec::new();
                    let before = cursor.clone();
                    let mut proposed = before.clone();
                    for _ in 0..cfg.batch_size {
                        match reader.next_item() {
                            Ok(Some(JsonlItem::Oversized(big))) => {
                                // Keep the range accounted for without the bytes:
                                // a quarantined stub carrying the line's hash.
                                let len = big.byte_end - big.byte_start;
                                let stub = serde_json::to_vec(&serde_json::json!({
                                    "oversized_record": {
                                        "bytes": len,
                                        "sha256": big.sha256,
                                        "max_record_bytes": max_record_bytes,
                                    }
                                }))
                                .unwrap_or_default();
                                let line = JsonlLine {
                                    byte_start: big.byte_start,
                                    byte_end: big.byte_end,
                                    content_hash: tv_domain::hash::ContentHash::sha256_bytes(&stub),
                                    line_bytes: stub,
                                };
                                records.push(tv_adapters::quarantine_record(
                                    &ctx,
                                    &line,
                                    format!(
                                        "record of {len} bytes exceeds max_record_bytes \
                                         {max_record_bytes}; stored as a hash stub"
                                    ),
                                ));
                                proposed.position = reader.position().to_string();
                            }
                            Ok(Some(JsonlItem::Record(rec))) => {
                                let line = JsonlLine {
                                    byte_start: rec.byte_start,
                                    byte_end: rec.byte_end,
                                    line_bytes: rec.line_bytes,
                                    content_hash: rec.content_hash,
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
                    if let Some(fp) = proposed.content_fingerprint.as_deref() {
                        proposed.content_fingerprint =
                            Some(set_tag(fp, "hu", first_user_flag(&sk)));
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
                            let at_end = raws.is_empty() && new_cursor.position == cursor.position;
                            if !at_end && batch_index >= batch_budget {
                                // More remains; this read is dropped and the
                                // next pass repeats it from the committed cursor.
                                budget_spent = true;
                                break;
                            }
                            if !raws.is_empty() && new_cursor.position == cursor.position {
                                errors.push(format!(
                                    "source {}: adapter {} returned rows without moving its cursor from {}; stopped this source so it cannot loop",
                                    src.id,
                                    adapter.name(),
                                    cursor.position
                                ));
                                source_error = true;
                                break;
                            }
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

        // Record versions for the rows just read, then re-read rows updated
        // in place, each as a new observation of its coordinate.
        if let Some(conn) = snap_conn.as_ref().filter(|_| !source_error) {
            let gen = ctx.source.generation.max(1);
            let synced = record_new_row_versions(vault, conn, &src.id, gen, &scans, &cursor)
                .and_then(|()| {
                    if gen != loaded_generation || cfg.force_rescan {
                        vault
                            .prune_sqlite_row_versions(&src.id, gen)
                            .map_err(|e| e.to_string())?;
                    }
                    if budget_spent {
                        return Ok(false);
                    }
                    Revisit {
                        vault: &mut *vault,
                        adapter,
                        ctx: &ctx,
                        cfg,
                        run_id: &run_id,
                    }
                    .run(
                        &scans,
                        &cursor,
                        &mut batch_index,
                        batch_budget,
                        &mut total,
                    )
                });
            match synced {
                Ok(complete) => budget_spent |= !complete,
                Err(e) => {
                    errors.push(format!("source {}: {e}", src.id));
                    source_error = true;
                }
            }
        }

        // Persist fingerprint / session context from the exact snapshot (or JSONL path)
        // that was ingested — never re-sample the live SQLite path, which may
        // already hold rows this pass did not read.
        // The JSONL prefix digest is computed at most once here and reused by the
        // manifest. With no batch committed the position did not move, so the
        // digest composed before the read loop still covers it.
        let mut jsonl_boundary: Option<String> = None;
        if !source_error {
            let file_fp = cursor
                .content_fingerprint
                .as_deref()
                .map(fingerprint_file_part)
                .map(str::to_string)
                .or(file_fp_opt.clone())
                .unwrap_or_default();
            if !file_fp.is_empty() {
                let cb = if matches!(src.kind, SourceKind::JsonlFile) {
                    let pos: u64 = cursor.position.parse().unwrap_or(0);
                    let composed = cursor
                        .content_fingerprint
                        .as_deref()
                        .and_then(|fp| extract_tag(fp, "cb"))
                        .filter(|cb| batch_index == 0 && boundary_covers(cb, pos));
                    let cb = match composed {
                        Some(cb) => Some(cb),
                        None if pos == 0 => Some(String::new()),
                        None => crate::jsonl::cursor_boundary_digest(&jsonl_path, pos).ok(),
                    };
                    jsonl_boundary = cb.clone();
                    cb.unwrap_or_default()
                } else {
                    String::new()
                };
                let sk = format!("{}:{}", src.id, src.path.display());
                let sess =
                    tv_adapters::providers::common::recall_file_session(&sk).unwrap_or_default();
                let mut composed = compose_fp_full(&file_fp, &cb, &sess);
                if matches!(src.kind, SourceKind::JsonlFile) {
                    composed = set_tag(&composed, "hu", first_user_flag(&sk));
                }
                // Settled only after this clean source read to its end. The
                // tag is absent when the process dies inside the read loop or
                // a SQLite source's batch budget ran out.
                if !budget_spent {
                    composed.push_str("#sq:1");
                }
                if cursor.content_fingerprint.as_deref() != Some(composed.as_str()) {
                    let mut after = cursor.clone();
                    after.content_fingerprint = Some(composed);
                    match vault.commit_batch_with_opts(
                        &run_id,
                        &src.id,
                        batch_index,
                        &cursor,
                        &after,
                        &[],
                        &[],
                        cfg.inline_threshold,
                        cfg.force_rescan,
                    ) {
                        Ok(_) => cursor = after,
                        // The data is committed; only the settled fingerprint is
                        // not, so the next pass reads this source again.
                        Err(e) => {
                            errors.push(format!(
                                "source {} final cursor commit failed (cursor stays at {}): {e}",
                                src.id, cursor.position
                            ));
                            source_error = true;
                        }
                    }
                }
            }
            // Source observation manifest: an independent count of what this
            // pass observed, which `verify` and `restore` check the raws against.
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
                    "boundary": jsonl_boundary,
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
        drop(snap_conn);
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
        if budget_spent {
            partial.push(format!(
                "{}: read {batch_index} batches this pass; the next pass continues from the committed cursor",
                src.path.display()
            ));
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
        unrecognized,
        errors,
        partial,
    })
}

/// The schema fingerprint of the snapshot this source's newest record was
/// read from.
fn committed_schema_fingerprint(vault: &Vault, source_id: &str) -> Option<String> {
    vault
        .conn()
        .query_row(
            "SELECT schema_fingerprint FROM raw_records WHERE source_id=?1
             ORDER BY rowid DESC LIMIT 1",
            [source_id],
            |r| r.get(0),
        )
        .ok()
        .flatten()
}

fn open_snapshot(snap: &std::path::Path) -> Result<rusqlite::Connection, String> {
    let uri = tv_domain::encoding::sqlite_file_uri(snap);
    rusqlite::Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| e.to_string())
}

/// Version every cursor table of the snapshot and find rows at or below each
/// high-water mark whose version moved since they were observed.
fn scan_changed_rows(
    vault: &Vault,
    source_id: &str,
    generation: u64,
    conn: &rusqlite::Connection,
    position: &str,
) -> Result<Vec<TableScan>, String> {
    let mut scans = Vec::new();
    for table in cursor_tables(position).map_err(|e| e.to_string())? {
        let stored = vault
            .sqlite_row_versions(source_id, generation, table.table)
            .map_err(|e| e.to_string())?;
        scans.push(scan_table(conn, table, &stored).map_err(|e| e.to_string())?);
    }
    Ok(scans)
}

/// Record versions for rows first observed this pass: above each table's
/// high-water mark when the pass began, up to the committed one. A version is
/// written only after its row is committed, so a crash between the two reads
/// that row again rather than skipping it.
fn record_new_row_versions(
    vault: &Vault,
    conn: &rusqlite::Connection,
    source_id: &str,
    generation: u64,
    scans: &[TableScan],
    cursor: &SourceCursor,
) -> Result<(), String> {
    for table in cursor_tables(&cursor.position).map_err(|e| e.to_string())? {
        let prior = scans.iter().find(|s| s.cursor.key == table.key);
        let start = prior.map(|s| s.cursor.hwm).unwrap_or(0);
        if table.hwm <= start {
            continue;
        }
        let read;
        let rows = match prior {
            Some(scan) => &scan.rows,
            None => {
                read = row_versions(conn, table.table).map_err(|e| e.to_string())?;
                &read
            }
        };
        let fresh: Vec<(i64, RowVersion)> = rows
            .iter()
            .filter(|(rowid, _)| *rowid > start && *rowid <= table.hwm)
            .copied()
            .collect();
        vault
            .record_sqlite_row_versions(source_id, generation, table.table, &fresh)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Re-reads SQLite rows that were updated in place.
struct Revisit<'a> {
    vault: &'a mut Vault,
    adapter: &'a dyn Adapter,
    ctx: &'a AdapterContext,
    cfg: &'a IngestConfig,
    run_id: &'a str,
}

impl Revisit<'_> {
    /// Commit every changed row as a new observation of its coordinate, then
    /// record its version. `Ok(false)` means the batch budget ran out first;
    /// the rows left keep their old version and are read on the next pass.
    fn run(
        &mut self,
        scans: &[TableScan],
        cursor: &SourceCursor,
        batch_index: &mut u32,
        batch_budget: u32,
        total: &mut IngestStats,
    ) -> Result<bool, String> {
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut read: Vec<(&'static str, i64, RowVersion)> = Vec::new();
        for scan in scans {
            for run in changed_runs(scan, self.cfg.batch_size) {
                let probe = SourceCursor {
                    position: revisit_position(&cursor.position, &scan.cursor.key, run.after)
                        .map_err(|e| e.to_string())?,
                    generation: cursor.generation,
                    content_fingerprint: None,
                };
                let (r, e, _) = self
                    .adapter
                    .read_sqlite_batch(self.ctx, &probe, run.len)
                    .map_err(|e| e.to_string())?;
                let rows = &scan.rows[run.rows.clone()];
                let prefix = format!("{}:rowid:", scan.cursor.coordinate_prefix());
                let got: Vec<i64> = r
                    .iter()
                    .filter_map(|raw| {
                        raw.coordinate
                            .coordinate
                            .strip_prefix(&prefix)?
                            .split(':')
                            .next()?
                            .parse()
                            .ok()
                    })
                    .collect();
                if got.len() != r.len() || got.iter().ne(rows.iter().map(|(rowid, _)| rowid)) {
                    return Err(format!(
                        "adapter {} did not return exactly rows {}..={} of `{}` when asked to re-read them; it must read each cursor key by rowid",
                        self.adapter.name(),
                        run.after + 1,
                        rows.last().map(|(rowid, _)| *rowid).unwrap_or(run.after),
                        scan.cursor.table
                    ));
                }
                raws.extend(r);
                ems.extend(e);
                read.extend(
                    rows.iter()
                        .map(|(rowid, v)| (scan.cursor.table, *rowid, *v)),
                );
                if raws.len() >= self.cfg.batch_size
                    && !self.commit(
                        cursor,
                        &mut raws,
                        &mut ems,
                        &mut read,
                        batch_index,
                        batch_budget,
                        total,
                    )?
                {
                    return Ok(false);
                }
            }
        }
        self.commit(
            cursor,
            &mut raws,
            &mut ems,
            &mut read,
            batch_index,
            batch_budget,
            total,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn commit(
        &mut self,
        cursor: &SourceCursor,
        raws: &mut Vec<tv_domain::raw::RawRecordEnvelope>,
        ems: &mut Vec<tv_domain::canonical::CanonicalEmission>,
        read: &mut Vec<(&'static str, i64, RowVersion)>,
        batch_index: &mut u32,
        batch_budget: u32,
        total: &mut IngestStats,
    ) -> Result<bool, String> {
        if raws.is_empty() {
            return Ok(true);
        }
        if *batch_index >= batch_budget {
            return Ok(false);
        }
        let source_id = &self.ctx.source.id;
        // The cursor does not move: these rows are at or below its marks.
        let stats = self
            .vault
            .commit_batch_with_opts(
                self.run_id,
                source_id,
                *batch_index,
                cursor,
                cursor,
                raws,
                ems,
                self.cfg.inline_threshold,
                self.cfg.force_rescan,
            )
            .map_err(|e| {
                format!(
                    "re-read batch {} failed (cursor stays at {}): {e}",
                    batch_index, cursor.position
                )
            })?;
        total.merge(&stats);
        *batch_index += 1;
        let generation = self.ctx.source.generation.max(1);
        read.sort_by_key(|(table, rowid, _)| (*table, *rowid));
        for chunk in read.chunk_by(|a, b| a.0 == b.0) {
            let versions: Vec<(i64, RowVersion)> =
                chunk.iter().map(|(_, rowid, v)| (*rowid, *v)).collect();
            self.vault
                .record_sqlite_row_versions(source_id, generation, chunk[0].0, &versions)
                .map_err(|e| e.to_string())?;
        }
        raws.clear();
        ems.clear();
        read.clear();
        Ok(true)
    }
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
            // `events.sqlite` belongs to no provider.
            include_unrecognized: true,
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

    fn hermes_db(dir: &std::path::Path, messages: usize) -> std::path::PathBuf {
        let path = dir.join("state.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, model TEXT,
                 started_at TEXT, ended_at TEXT, title TEXT, cwd TEXT,
                 message_count INTEGER, tool_call_count INTEGER);
             CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT,
                 content TEXT, tool_call_id TEXT, tool_calls TEXT, tool_name TEXT,
                 timestamp TEXT, finish_reason TEXT, active INTEGER);
             INSERT INTO sessions (id) VALUES ('h1');",
        )
        .unwrap();
        for i in 0..messages {
            conn.execute(
                "INSERT INTO messages (session_id, role, content) VALUES ('h1', 'user', ?1)",
                [format!("m{i}")],
            )
            .unwrap();
        }
        path
    }

    #[test]
    fn a_spent_batch_budget_is_progress_and_the_next_pass_continues() {
        let store = tempfile::tempdir().unwrap();
        hermes_db(store.path(), 6);
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let cfg = IngestConfig {
            roots: vec![store.path().to_path_buf()],
            batch_size: 2,
            ..IngestConfig::default()
        };
        let first = ingest_within(&mut vault, &cfg, 2).unwrap();
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert_eq!(first.partial.len(), 1, "{:?}", first.partial);
        assert_eq!(first.sources_processed, 1);
        assert_eq!(first.stats.inserted, 4);
        let (_, fp) = cursor_fp(&vault);
        assert!(
            !fp.contains("#sq:1"),
            "a partial source must not settle: {fp}"
        );

        let rest = ingest_within(&mut vault, &cfg, 2).unwrap();
        assert!(rest.errors.is_empty(), "{:?}", rest.errors);
        assert!(rest.partial.is_empty(), "{:?}", rest.partial);
        assert_eq!(rest.stats.inserted, 3);
        let (_, fp) = cursor_fp(&vault);
        assert!(fp.contains("#sq:1"), "{fp}");
        assert!(vault.verify().unwrap().ok);
    }

    #[test]
    fn a_failed_final_cursor_commit_is_reported_and_leaves_the_source_unsettled() {
        let store = tempfile::tempdir().unwrap();
        events_db(store.path());
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        vault
            .conn()
            .execute_batch(
                "CREATE TRIGGER refuse_settle BEFORE UPDATE ON source_cursors
                 WHEN NEW.content_fingerprint LIKE '%#sq:1%'
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        let out = ingest_dir(&mut vault, store.path(), false);
        assert!(
            out.errors
                .iter()
                .any(|e| e.contains("final cursor commit failed") && e.contains("disk full")),
            "{:?}",
            out.errors
        );
        assert_eq!(out.sources_processed, 0);
        let (_, fp) = cursor_fp(&vault);
        assert!(!fp.contains("#sq:1"), "{fp}");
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

    fn pi_store(dir: &std::path::Path) -> std::path::PathBuf {
        let pi = dir.join("pi");
        std::fs::create_dir_all(&pi).unwrap();
        let path = pi.join("session.jsonl");
        std::fs::write(
            &path,
            "{\"type\":\"session\",\"version\":3,\"id\":\"pi-1\"}\n\
             {\"type\":\"message\",\"id\":\"m1\",\"role\":\"user\",\"sessionId\":\"pi-1\",\"content\":\"hi\"}\n",
        )
        .unwrap();
        path
    }

    fn append(path: &std::path::Path, text: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    /// The manifest row is replaced in place; its timestamp shows a write.
    fn manifest_written_at(vault: &Vault) -> String {
        vault
            .conn()
            .query_row(
                "SELECT group_concat(observed_at) FROM source_observation_manifests",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// An unchanged JSONL history is skipped once a clean pass
    /// settled it: no prefix digest, no fingerprint commit, no new manifest.
    #[test]
    fn unchanged_jsonl_is_settled_and_not_rehashed() {
        let store = tempfile::tempdir().unwrap();
        let file = pi_store(store.path());
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();

        let first = ingest_dir(&mut vault, store.path(), false);
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert!(first.stats.inserted > 0);
        let (_, fp) = cursor_fp(&vault);
        assert!(fp.contains("#sq:1"), "{fp}");

        let digests = crate::jsonl::prefix_digests();
        let manifests = manifest_written_at(&vault);
        let again = ingest_dir(&mut vault, store.path(), false);
        assert!(again.errors.is_empty(), "{:?}", again.errors);
        assert_eq!(again.stats.inserted, 0);
        assert_eq!(again.sources_processed, 1);
        assert_eq!(crate::jsonl::prefix_digests(), digests, "no-op pass hashed");
        assert_eq!(
            manifest_written_at(&vault),
            manifests,
            "no-op pass wrote a manifest"
        );
        assert_eq!(cursor_fp(&vault).1, fp);

        // New data is read and settles again.
        append(
            &file,
            "{\"type\":\"message\",\"id\":\"m2\",\"role\":\"assistant\",\"sessionId\":\"pi-1\",\"content\":\"ok\"}\n",
        );
        let grown = ingest_dir(&mut vault, store.path(), false);
        assert!(grown.stats.inserted > 0);
        assert!(cursor_fp(&vault).1.contains("#sq:1"));

        // A cursor without the settled tag (a killed pass) is read again.
        vault
            .conn()
            .execute(
                "UPDATE source_cursors SET content_fingerprint = replace(content_fingerprint, '#sq:1', '')",
                [],
            )
            .unwrap();
        let manifests = manifest_written_at(&vault);
        let resumed = ingest_dir(&mut vault, store.path(), false);
        assert!(resumed.errors.is_empty(), "{:?}", resumed.errors);
        assert_ne!(
            manifest_written_at(&vault),
            manifests,
            "an unsettled source was skipped"
        );
        assert!(cursor_fp(&vault).1.contains("#sq:1"));
    }

    /// The settled skip keeps the source's generation, so verify still
    /// reconciles it with the cursor after a rewrite.
    #[test]
    fn settled_skip_keeps_a_bumped_generation() {
        let store = tempfile::tempdir().unwrap();
        let file = pi_store(store.path());
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        ingest_dir(&mut vault, store.path(), false);
        // A rewrite (not an append) resets to generation 2.
        std::fs::write(
            &file,
            "{\"type\":\"session\",\"version\":3,\"id\":\"pi-2\"}\n",
        )
        .unwrap();
        let rewritten = ingest_dir(&mut vault, store.path(), false);
        assert!(rewritten.errors.is_empty(), "{:?}", rewritten.errors);
        let skipped = ingest_dir(&mut vault, store.path(), false);
        assert_eq!(skipped.stats.inserted, 0);
        let (cursor_gen, source_gen): (i64, i64) = vault
            .conn()
            .query_row(
                "SELECT c.generation, s.generation FROM source_cursors c
                 JOIN source_objects s ON s.id = c.source_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(cursor_gen, 2);
        assert_eq!(source_gen, cursor_gen);
        let report = vault.verify().unwrap();
        assert_eq!(report.cursor_generation_mismatches, 0, "{report:?}");
    }

    /// The source row's generation and schema fingerprint, and its cursor's
    /// generation.
    fn source_state(vault: &Vault) -> (i64, i64, Option<String>) {
        vault
            .conn()
            .query_row(
                "SELECT c.generation, s.generation, s.schema_fingerprint FROM source_cursors c
                 JOIN source_objects s ON s.id = c.source_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }

    /// Replace the Hermes store at `db` with a new file (a new inode), which
    /// starts generation 2 on the next pass.
    fn replace_hermes_db(db: &std::path::Path, messages: usize) {
        let other = tempfile::tempdir().unwrap();
        let replacement = hermes_db(other.path(), messages);
        std::fs::rename(&replacement, db).unwrap();
    }

    /// The SQLite settled skip keeps the generation and schema fingerprint the
    /// settling pass wrote, so verify still reconciles the source with its
    /// cursor after the store was replaced.
    #[test]
    fn sqlite_settled_skip_keeps_a_bumped_generation() {
        let store = tempfile::tempdir().unwrap();
        let db = hermes_db(store.path(), 2);
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let cfg = IngestConfig {
            roots: vec![store.path().to_path_buf()],
            ..IngestConfig::default()
        };
        let first = ingest(&mut vault, &cfg).unwrap();
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        replace_hermes_db(&db, 3);
        let replaced = ingest(&mut vault, &cfg).unwrap();
        assert!(replaced.errors.is_empty(), "{:?}", replaced.errors);
        let settled = source_state(&vault);
        assert_eq!(
            settled.0, 2,
            "the replaced store did not start generation 2"
        );
        assert!(settled.2.is_some(), "{settled:?}");
        assert!(cursor_fp(&vault).1.contains("#sq:1"));

        reset_snapshot_calls();
        let skipped = ingest(&mut vault, &cfg).unwrap();
        assert!(skipped.errors.is_empty(), "{:?}", skipped.errors);
        assert_eq!(skipped.sources_processed, 1);
        assert_eq!(snapshot_calls(), 0, "the unchanged store was not skipped");
        assert_eq!(source_state(&vault), settled);
        let report = vault.verify().unwrap();
        assert_eq!(report.cursor_generation_mismatches, 0, "{report:?}");
        assert!(report.ok, "{report:?}");
    }

    /// A source that stops before it is read (here its fingerprint fails)
    /// still keeps its cursor's generation.
    #[cfg(unix)]
    #[test]
    fn a_source_that_fails_early_keeps_its_generation() {
        use std::os::unix::fs::PermissionsExt;
        let store = tempfile::tempdir().unwrap();
        let db = hermes_db(store.path(), 2);
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let cfg = IngestConfig {
            roots: vec![store.path().to_path_buf()],
            ..IngestConfig::default()
        };
        ingest(&mut vault, &cfg).unwrap();
        replace_hermes_db(&db, 3);
        let replaced = ingest(&mut vault, &cfg).unwrap();
        assert!(replaced.errors.is_empty(), "{:?}", replaced.errors);
        assert_eq!(source_state(&vault).0, 2);

        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&db).is_ok() {
            // Running as root: permissions do not apply.
            return;
        }
        let failed = ingest(&mut vault, &cfg).unwrap();
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!failed.errors.is_empty(), "the unreadable store was read");
        let (cursor_gen, source_gen, _) = source_state(&vault);
        assert_eq!((cursor_gen, source_gen), (2, 2));
        let report = vault.verify().unwrap();
        assert_eq!(report.cursor_generation_mismatches, 0, "{report:?}");
    }

    /// A line over the record limit is quarantined as a hash stub,
    /// the cursor moves past it, and the next line is ingested.
    #[test]
    fn oversized_line_is_quarantined_and_the_source_moves_on() {
        let store = tempfile::tempdir().unwrap();
        let file = pi_store(store.path());
        let big = format!(
            "{{\"type\":\"message\",\"id\":\"big\",\"role\":\"assistant\",\"content\":\"{}\"}}",
            "x".repeat(4096)
        );
        append(&file, &format!("{big}\n"));
        append(
            &file,
            "{\"type\":\"message\",\"id\":\"after\",\"role\":\"assistant\",\"sessionId\":\"pi-1\",\"content\":\"after\"}\n",
        );
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let cfg = IngestConfig {
            roots: vec![store.path().to_path_buf()],
            max_record_bytes: 1024,
            ..IngestConfig::default()
        };
        let out = ingest(&mut vault, &cfg).unwrap();
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.stats.quarantined, 1);

        let (reason, payload): (String, String) = vault
            .conn()
            .query_row(
                "SELECT parse_reason, native_type FROM raw_records WHERE parse_state='quarantined'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(reason.contains("exceeds max_record_bytes"), "{reason}");
        assert_eq!(payload, "quarantine");
        let stub: String = vault
            .conn()
            .query_row(
                "SELECT payload_json FROM raw_records WHERE parse_state='quarantined'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            !stub.contains(&"x".repeat(64)),
            "the oversized bytes were stored"
        );

        let after: i64 = vault
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM raw_records WHERE native_id='after'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(after, 1, "the line after the oversized one was not read");
        let (position, _) = cursor_fp(&vault);
        assert_eq!(
            position,
            std::fs::metadata(&file).unwrap().len().to_string()
        );
        let report = vault.verify().unwrap();
        assert!(report.ok, "{report:?}");
    }

    #[test]
    fn record_limit_defaults_to_the_adapter() {
        let cfg = IngestConfig::default();
        let codex = registry::get("codex").unwrap();
        let pi = registry::get("pi").unwrap();
        assert_eq!(record_limit(&cfg, codex), 32 * 1024 * 1024);
        assert_eq!(record_limit(&cfg, pi), 16 * 1024 * 1024);
        let set = IngestConfig {
            max_record_bytes: 1024,
            ..IngestConfig::default()
        };
        assert_eq!(record_limit(&set, codex), 1024);
    }

    fn run_state(vault: &Vault, run_id: &str) -> String {
        vault
            .conn()
            .query_row("SELECT state FROM ingest_runs WHERE id=?1", [run_id], |r| {
                r.get(0)
            })
            .unwrap()
    }

    /// A file that cannot be opened is that source's error. The
    /// other sources are ingested and the run is finished.
    #[test]
    fn unopenable_file_is_a_source_error_and_the_run_finishes() {
        let store = tempfile::tempdir().unwrap();
        pi_store(store.path());
        let other = store.path().join("grok/sess-1");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join("events.jsonl"),
            "{\"type\":\"user_message\",\"session_id\":\"g1\",\"text\":\"hi\"}\n",
        )
        .unwrap();
        let vanished = store.path().join("pi/session.jsonl");
        FAIL_OPEN.with(|slot| *slot.borrow_mut() = Some(vanished.clone()));
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let out = ingest(
            &mut vault,
            &IngestConfig {
                roots: vec![store.path().to_path_buf()],
                ..IngestConfig::default()
            },
        );
        FAIL_OPEN.with(|slot| *slot.borrow_mut() = None);
        let out = out.expect("one bad file must not abort the run");
        assert!(
            out.errors.iter().any(|e| e.contains("open")),
            "{:?}",
            out.errors
        );
        assert_eq!(out.sources_processed, 1);
        assert!(out.stats.inserted > 0, "the readable source was dropped");
        assert_eq!(run_state(&vault, &out.run_id), "completedwitherrors");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_does_not_stop_the_other_sources() {
        use std::os::unix::fs::PermissionsExt;
        let store = tempfile::tempdir().unwrap();
        let file = pi_store(store.path());
        let other = store.path().join("grok/sess-1");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join("events.jsonl"),
            "{\"type\":\"user_message\",\"session_id\":\"g1\",\"text\":\"hi\"}\n",
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&file).is_ok() {
            // Running as root: permissions do not apply.
            return;
        }
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let out = ingest_dir(&mut vault, store.path(), false);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!out.errors.is_empty());
        assert!(out.stats.inserted > 0);
        assert_eq!(run_state(&vault, &out.run_id), "completedwitherrors");
    }

    /// An unchanged dsh `.jsonl.zstd` log is not decoded again.
    #[test]
    fn unchanged_zstd_log_is_not_decoded_again() {
        let store = tempfile::tempdir().unwrap();
        let dir = store.path().join(".dsh/sessions/proj/sess-1");
        std::fs::create_dir_all(&dir).unwrap();
        let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc.include_checksum(true).unwrap();
        std::io::Write::write_all(
            &mut enc,
            b"{\"type\":\"user/message\",\"seq\":1,\"data\":{\"message\":{\"role\":\"user\",\"content\":\"hi\"}}}\n",
        )
        .unwrap();
        std::fs::write(dir.join("session.jsonl.zstd"), enc.finish().unwrap()).unwrap();
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let first = ingest_dir(&mut vault, store.path(), false);
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert!(first.stats.inserted > 0);
        let decoded = crate::zstd_jsonl::decodes();
        let again = ingest_dir(&mut vault, store.path(), false);
        assert!(again.errors.is_empty(), "{:?}", again.errors);
        assert_eq!(
            crate::zstd_jsonl::decodes(),
            decoded,
            "unchanged log decoded"
        );
    }

    /// A refused walk root reads nothing and says why.
    #[test]
    fn a_refused_walk_root_is_an_error_not_a_clean_pass() {
        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(vault_dir.path()).unwrap();
        let out = ingest_dir(&mut vault, std::path::Path::new("/"), false);
        assert_eq!(out.sources_processed, 0);
        assert!(
            out.errors
                .iter()
                .any(|e| e.starts_with(WALK_ROOT_REFUSED) && e.contains("such as")),
            "{:?}",
            out.errors
        );
        assert_eq!(run_state(&vault, &out.run_id), "failed");
    }
}
