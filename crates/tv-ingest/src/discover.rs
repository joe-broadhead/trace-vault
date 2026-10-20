use crate::config::IngestConfig;
use std::path::Path;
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
            if confine_path(path, &cfg.roots).is_err() {
                results.push(DiscoveryResult {
                    source: None,
                    decision: DiscoveryDecision::Rejected,
                    reason: format!("path escapes configured roots: {}", path.display()),
                });
                continue;
            }
            if !seen_paths.insert(path.to_path_buf()) {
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

    // Normalize separators before substring matching: provider heuristics below
    // use `/`-anchored needles (e.g. "/pi/"), which never match a Windows path's
    // backslashes -- so `.pi`/`pi` sessions were silently classified as the
    // generic `reference` provider there. Lowercased for case-insensitive match.
    let path_l = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    // Gzip JSONL is not yet streamed; do not claim support (audit re-P0-3).
    if name.ends_with(".jsonl.gz") || name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")
    {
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
        } else if path_l.contains("/.prime/agent/sessions") || path_l.contains("/providers/prime/")
        {
            "prime"
        } else if name.starts_with("session")
            && (path_l.contains("/.dsh/") || path_l.contains("/providers/dsh/"))
        {
            "dsh"
        } else if path_l.contains("/.pi/") || path_l.contains("/pi/") {
            "pi"
        } else if path_l.contains("openclaw") {
            "openclaw"
        } else {
            "reference"
        };
        (provider, SourceKind::JsonlFile)
    } else if name == "opencode.db" || (name.ends_with(".db") && path_l.contains("opencode")) {
        ("opencode", SourceKind::SqliteDb)
    } else if name == "state.db" || path_l.contains("hermes") && name.ends_with(".db") {
        ("hermes", SourceKind::SqliteDb)
    } else if name.ends_with(".sqlite") || name.ends_with(".sqlite3") || name.ends_with(".db") {
        let provider = if path_l.contains("/pi-durable/sessions/")
            || path_l.contains("/providers/pi-durable/")
        {
            "pi-durable"
        } else if name == "sessions.db" && path_l.contains("/goose/") {
            "goose"
        } else if path_l.contains("openclaw") {
            "openclaw"
        } else if path_l.contains("opencode") {
            "opencode"
        } else if path_l.contains("hermes") {
            "hermes"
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

#[cfg(test)]
mod tests {
    use super::discover_sources;
    use crate::config::IngestConfig;
    use std::fs;
    use tv_domain::source::DiscoveryDecision;

    #[test]
    fn classifies_goose_prime_dsh_and_pi_durable() {
        let root = tempfile::tempdir().unwrap();
        let files = [
            (
                ".prime/agent/sessions/sess.jsonl",
                "prime",
                DiscoveryDecision::Included,
            ),
            (
                ".dsh/storages/sess-1/session.v3.jsonl",
                "dsh",
                DiscoveryDecision::Included,
            ),
            (
                ".local/share/goose/sessions/sessions.db",
                "goose",
                DiscoveryDecision::Included,
            ),
            (
                "work/.harness-relay/pi-durable/sessions/hr-1.sqlite",
                "pi-durable",
                DiscoveryDecision::Included,
            ),
        ];
        for (rel, _, _) in &files {
            let path = root.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"\n").unwrap();
        }
        let zstd = root
            .path()
            .join(".dsh/storages/sess-1/session.v3.jsonl.zstd");
        fs::write(&zstd, b"frame").unwrap();

        let cfg = IngestConfig {
            roots: vec![root.path().to_path_buf()],
            ..IngestConfig::default()
        };
        let report = discover_sources(&cfg);
        let provider = |rel: &str| {
            report
                .results
                .iter()
                .find(|r| r.source.as_ref().is_some_and(|s| s.path.ends_with(rel)))
                .map(|r| r.source.as_ref().unwrap().provider.as_str())
        };
        assert_eq!(provider("sess.jsonl"), Some("prime"));
        assert_eq!(provider("session.v3.jsonl"), Some("dsh"));
        assert_eq!(provider("sessions.db"), Some("goose"));
        assert_eq!(provider("hr-1.sqlite"), Some("pi-durable"));
        let skipped = report.results.iter().any(|r| {
            r.decision == DiscoveryDecision::Skipped
                && r.reason.contains("compressed jsonl")
                && r.source.is_none()
        });
        assert!(skipped, "{:?}", report.results);
    }
}
