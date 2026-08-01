use crate::config::IngestConfig;
use std::path::{Path, PathBuf};
use tv_domain::ids::source_id;
use tv_domain::source::{
    make_installation, path_portable, DiscoveryDecision, DiscoveryResult, Installation, SourceKind,
    SourceObject,
};
use tv_store::{confine_path, is_hostile_path};
use walkdir::WalkDir;

pub struct DiscoveryReport {
    pub installation: Installation,
    pub results: Vec<DiscoveryResult>,
}

pub fn discover_sources(cfg: &IngestConfig) -> DiscoveryReport {
    let installation = make_installation(cfg.roots.clone());
    let mut results = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();
    let allowed_roots: Vec<PathBuf> = cfg.roots.clone();

    for root in &cfg.roots {
        if !root.exists() {
            results.push(DiscoveryResult {
                source: None,
                decision: DiscoveryDecision::Rejected,
                reason: format!("root does not exist: {}", root.display()),
            });
            continue;
        }
        // Depth 16 covers Claude project/subagent trees and Pi session folders.
        for entry in WalkDir::new(root).follow_links(false).max_depth(16) {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let path_s = path.to_string_lossy();
            if is_hostile_path(&path_s) {
                results.push(DiscoveryResult {
                    source: None,
                    decision: DiscoveryDecision::Rejected,
                    reason: format!("hostile path rejected: {}", path.display()),
                });
                continue;
            }
            // Confinement: discovered files must stay under configured roots.
            if confine_path(path, &allowed_roots).is_err() {
                results.push(DiscoveryResult {
                    source: None,
                    decision: DiscoveryDecision::Rejected,
                    reason: format!("path escapes configured roots: {}", path.display()),
                });
                continue;
            }
            let canon = path.to_path_buf();
            if !seen_paths.insert(canon.clone()) {
                continue;
            }
            if let Some(r) = classify_file(&installation, path, cfg) {
                results.push(r);
            }
        }
    }

    DiscoveryReport {
        installation,
        results,
    }
}

fn classify_file(
    installation: &Installation,
    path: &Path,
    cfg: &IngestConfig,
) -> Option<DiscoveryResult> {
    let name = path.file_name()?.to_string_lossy();
    // Skip WAL/SHM sidecars
    if name.ends_with("-wal") || name.ends_with("-shm") || name.ends_with(".migrated") {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason: format!("sqlite sidecar/migrated file {}", path.display()),
        });
    }

    if let Some(reason) = cfg.path_excluded(path) {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason,
        });
    }

    let path_l = path.to_string_lossy().to_ascii_lowercase();
    // Gzip JSONL is not yet streamed; do not claim support (audit re-P0-3).
    if name.ends_with(".jsonl.gz") || name.ends_with(".jsonl.zst") {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason: format!(
                "compressed jsonl not supported yet (use uncompressed .jsonl): {}",
                path.display()
            ),
        });
    }

    let (provider, kind) = if name.ends_with(".jsonl") {
        let provider = if path_l.contains("claude") {
            "claude-code"
        } else if path_l.contains("codex") || name.starts_with("rollout-") {
            "codex"
        } else if path_l.contains("/.grok/") || path_l.contains("grok") {
            "grok"
        } else if path_l.contains("/.pi/") || path_l.contains("/pi/") {
            "pi"
        } else if path_l.contains("openclaw") {
            "openclaw"
        } else if path_l.contains("star-trace") || path_l.contains("startrace") {
            "startrace"
        } else {
            "reference"
        };
        (provider, SourceKind::JsonlFile)
    } else if name == "journal.sqlite3"
        || name.starts_with("journal") && (name.ends_with(".sqlite3") || name.ends_with(".sqlite"))
        || (name.ends_with(".sqlite3") || name.ends_with(".sqlite"))
            && (path_l.contains("star-trace") || path_l.contains("startrace"))
    {
        ("startrace", SourceKind::SqliteDb)
    } else if name == "opencode.db" || (name.ends_with(".db") && path_l.contains("opencode")) {
        ("opencode", SourceKind::SqliteDb)
    } else if name == "state.db" || path_l.contains("hermes") && name.ends_with(".db") {
        ("hermes", SourceKind::SqliteDb)
    } else if name.ends_with(".sqlite") || name.ends_with(".sqlite3") || name.ends_with(".db") {
        let provider = if path_l.contains("openclaw") {
            "openclaw"
        } else if path_l.contains("opencode") {
            "opencode"
        } else if path_l.contains("hermes") {
            "hermes"
        } else if name == "journal.sqlite3"
            || name.starts_with("journal")
            || path_l.contains("startrace")
            || path_l.contains("star-trace")
        {
            "startrace"
        } else {
            "reference-sqlite"
        };
        (provider, SourceKind::SqliteDb)
    } else {
        return None;
    };

    // Skip FTS-ish or non-trace DBs for hermes kanban etc.
    if provider == "hermes" && name != "state.db" {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason: format!("hermes non-state db skipped: {}", path.display()),
        });
    }

    if cfg.provider_excluded(provider) {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason: format!(
                "provider {provider} excluded by policy for {}",
                path.display()
            ),
        });
    }

    if let Some(filter) = &cfg.providers {
        if !filter.iter().any(|p| p == provider) {
            return Some(DiscoveryResult {
                source: None,
                decision: DiscoveryDecision::Skipped,
                reason: format!("provider {provider} filtered out for {}", path.display()),
            });
        }
    }

    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len());
    let mtime_ms = meta.and_then(|m| {
        m.modified().ok().and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|d| d.as_millis() as i64)
        })
    });

    // Source identity is installation + provider + kind + *portable* path so the
    // same home-relative source is stable across machines/renames of the absolute
    // root (audit re-P0: path/placeholder-derived identity).
    let portable = path_portable(path);
    let sid = source_id(&installation.id, provider, &portable, &format!("{kind:?}")).into_string();

    let src = SourceObject {
        id: sid,
        installation_id: installation.id.clone(),
        provider: provider.into(),
        kind,
        path: path.to_path_buf(),
        portable_path: portable,
        schema_fingerprint: None,
        generation: 1,
        size_bytes: size,
        mtime_ms,
    };

    Some(DiscoveryResult {
        source: Some(src),
        decision: DiscoveryDecision::Included,
        reason: format!("matched {provider} source at {}", path.display()),
    })
}

#[allow(dead_code)]
fn _pb() -> PathBuf {
    PathBuf::new()
}
