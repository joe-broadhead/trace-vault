use crate::config::IngestConfig;
use std::path::{Path, PathBuf};
use tv_domain::ids::source_id;
use tv_domain::source::{
    make_installation, path_portable, DiscoveryDecision, DiscoveryResult, Installation, SourceKind,
    SourceObject,
};
use walkdir::WalkDir;

pub struct DiscoveryReport {
    pub installation: Installation,
    pub results: Vec<DiscoveryResult>,
}

pub fn discover_sources(cfg: &IngestConfig) -> DiscoveryReport {
    let installation = make_installation(cfg.roots.clone());
    let mut results = Vec::new();

    for root in &cfg.roots {
        if !root.exists() {
            results.push(DiscoveryResult {
                source: None,
                decision: DiscoveryDecision::Rejected,
                reason: format!("root does not exist: {}", root.display()),
            });
            continue;
        }
        // Conventional patterns for reference + known agent roots
        for entry in WalkDir::new(root).follow_links(false).max_depth(6) {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if path.is_file() {
                if let Some(r) = classify_file(&installation, path, cfg) {
                    results.push(r);
                }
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
    let (provider, kind) = if name.ends_with(".jsonl") || name.ends_with(".jsonl.gz") {
        // reference adapter uses *.jsonl under any root; also map known names
        let provider = if path_contains(path, "star-trace") {
            "startrace"
        } else if path_contains(path, "claude") {
            "claude-code"
        } else if path_contains(path, "codex") {
            "codex"
        } else if path_contains(path, "grok") {
            "grok"
        } else if path_contains(path, ".pi") || path_contains(path, "pi-") {
            "pi"
        } else {
            "reference"
        };
        (provider, SourceKind::JsonlFile)
    } else if name.ends_with(".sqlite3") || name.ends_with(".sqlite") || name.ends_with(".db") {
        let provider = if name == "journal.sqlite3" || path_contains(path, "star-trace") {
            "startrace"
        } else if path_contains(path, "opencode") {
            "opencode"
        } else if path_contains(path, "hermes") {
            "hermes"
        } else if path_contains(path, "openclaw") {
            "openclaw"
        } else {
            "reference-sqlite"
        };
        (provider, SourceKind::SqliteDb)
    } else {
        return None;
    };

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

    let sid = source_id(
        &installation.id,
        provider,
        &path.display().to_string(),
        &format!("{kind:?}"),
    )
    .into_string();

    let src = SourceObject {
        id: sid,
        installation_id: installation.id.clone(),
        provider: provider.into(),
        kind,
        path: path.to_path_buf(),
        portable_path: path_portable(path),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: size,
        mtime_ms,
    };

    Some(DiscoveryResult {
        source: Some(src),
        decision: DiscoveryDecision::Included,
        reason: format!("matched conventional source at {}", path.display()),
    })
}

fn path_contains(path: &Path, needle: &str) -> bool {
    path.to_string_lossy().to_ascii_lowercase().contains(needle)
}

#[allow(dead_code)]
fn _pb() -> PathBuf {
    PathBuf::new()
}
