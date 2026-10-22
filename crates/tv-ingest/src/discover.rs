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

enum DshFile {
    Include { zstd: bool },
    Skip(String),
    NotDsh,
}

fn normalized_root(root: &Path) -> String {
    root.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
        .trim_end_matches('/')
        .to_string()
}

fn path_under(path_l: &str, root_norm: &str) -> bool {
    if root_norm.is_empty() {
        return false;
    }
    path_l.starts_with(root_norm)
        && (path_l.len() == root_norm.len()
            || path_l.as_bytes().get(root_norm.len()) == Some(&b'/'))
}

fn dsh_tree(path_l: &str, cfg: &IngestConfig) -> bool {
    if path_l.contains("/.dsh/") || path_l.contains("/providers/dsh/") {
        return true;
    }
    // A bot `[dsh] home` is not under a directory named `.dsh`. The caller
    // names that `sessions` directory in `dsh_roots`. Grok, Prime, and Pi
    // Durable also end in `/sessions`, so the suffix is not membership.
    cfg.dsh_roots
        .iter()
        .any(|root| path_under(path_l, &normalized_root(root)))
}

/// Canonical generation: `session.jsonl` is 0, `session.vN.jsonl` is N with no
/// leading zero. `.jsonl.zstd` is the same name plus the zstd suffix. `.zst`
/// is not a dsh name.
fn dsh_generation(name: &str) -> Option<(u32, bool)> {
    let (base, zstd) = if let Some(base) = name.strip_suffix(".jsonl.zstd") {
        (base, true)
    } else if let Some(base) = name.strip_suffix(".jsonl") {
        (base, false)
    } else {
        return None;
    };
    if base == "session" {
        return Some((0, zstd));
    }
    let rest = base.strip_prefix("session.v")?;
    if rest.is_empty() || rest.as_bytes()[0] == b'0' || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let version: u32 = rest.parse().ok()?;
    if version == 0 {
        return None;
    }
    Some((version, zstd))
}

fn dsh_file(path: &Path, name: &str, path_l: &str, cfg: &IngestConfig) -> DshFile {
    if !dsh_tree(path_l, cfg) {
        return DshFile::NotDsh;
    }
    let Some((version, zstd)) = dsh_generation(name) else {
        if name.ends_with(".jsonl")
            || name.ends_with(".jsonl.zstd")
            || name.ends_with(".jsonl.zst")
            || name.ends_with(".jsonl.gz")
        {
            return DshFile::Skip(format!("not a dsh session generation: {}", path.display()));
        }
        return DshFile::NotDsh;
    };
    match dsh_authoritative(path, version) {
        Ok(true) => DshFile::Include { zstd },
        Ok(false) => DshFile::Skip(format!(
            "dsh keeps the highest session generation only: {}",
            path.display()
        )),
        Err(reason) => DshFile::Skip(reason),
    }
}

fn dsh_authoritative(path: &Path, version: u32) -> Result<bool, String> {
    let Some(dir) = path.parent() else {
        return Err(format!("dsh log has no directory: {}", path.display()));
    };
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("dsh session directory {}: {e}", dir.display()))?;
    let mut max = version;
    let mut plain = false;
    let mut zstd = false;
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        let Some((found, is_zstd)) = dsh_generation(&name) else {
            continue;
        };
        if is_zstd {
            zstd = true;
        } else {
            plain = true;
        }
        if found > max {
            max = found;
        }
    }
    if plain && zstd {
        return Err(format!(
            "dsh session directory mixes plain and zstd logs: {}",
            dir.display()
        ));
    }
    Ok(version == max)
}

fn prime_session_path(path_l: &str) -> bool {
    if path_l.contains("/providers/prime/") {
        return true;
    }
    for needle in ["/.prime/agent/sessions/", "/.prime/agent/sessions-archive/"] {
        if path_l.contains(needle) || path_l.ends_with(needle.trim_end_matches('/')) {
            return true;
        }
    }
    false
}

fn goose_sessions_db(name: &str, path_l: &str) -> bool {
    name == "sessions.db"
        && (path_l.contains("/goose/sessions/sessions.db") || path_l.contains("/providers/goose/"))
}

/// When ingest was asked for exactly one provider, files under that pass's
/// roots keep that provider. An absolute OpenClaw `state_dir` does not
/// contain the word "openclaw", so the path heuristic would call it reference.
fn forced_provider<'a>(path: &Path, cfg: &'a IngestConfig) -> Option<&'a str> {
    let name = path.file_name()?.to_string_lossy();
    let interesting = name.ends_with(".jsonl")
        || name.ends_with(".sqlite")
        || name.ends_with(".sqlite3")
        || name.ends_with(".db");
    if !interesting {
        return None;
    }
    let ids = cfg.providers.as_ref()?;
    if ids.len() != 1 {
        return None;
    }
    if !cfg.roots.iter().any(|root| path.starts_with(root)) {
        return None;
    }
    Some(ids[0].as_str())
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
    // dsh's authoritative log is the highest canonical generation in one
    // session directory. Other compressed JSONL, including gzip and `.zst`,
    // is still not a session source.
    let dsh = dsh_file(path, &name, &path_l, cfg);
    if let DshFile::Skip(reason) = dsh {
        return Some(DiscoveryResult {
            source: None,
            decision: DiscoveryDecision::Skipped,
            reason,
        });
    }
    let zstd_dsh = matches!(dsh, DshFile::Include { zstd: true });
    let plain_dsh = matches!(dsh, DshFile::Include { zstd: false });
    if name.ends_with(".jsonl.gz")
        || ((name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")) && !zstd_dsh)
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

    let (provider, kind) = if zstd_dsh || plain_dsh {
        ("dsh", SourceKind::JsonlFile)
    } else if let Some(forced) = forced_provider(path, cfg) {
        let kind = if name.ends_with(".jsonl") {
            SourceKind::JsonlFile
        } else {
            SourceKind::SqliteDb
        };
        (forced, kind)
    } else if name.ends_with(".jsonl") {
        let provider = if prime_session_path(&path_l) {
            "prime"
        } else if path_l.contains("claude") {
            "claude-code"
        } else if path_l.contains("codex") || name.starts_with("rollout-") {
            "codex"
        } else if path_l.contains("/.grok/") || path_l.contains("grok") {
            "grok"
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
        } else if goose_sessions_db(&name, &path_l) {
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
                ".dsh/sessions/proj/sess-plain/session.v3.jsonl",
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
            .join(".dsh/sessions/proj/sess-zstd/session.v4.jsonl.zstd");
        fs::create_dir_all(zstd.parent().unwrap()).unwrap();
        fs::write(&zstd, b"frame").unwrap();
        let older = root
            .path()
            .join(".dsh/sessions/proj/sess-zstd/session.v3.jsonl.zstd");
        fs::write(&older, b"frame").unwrap();
        let mixed_dir = root.path().join(".dsh/sessions/proj/sess-mixed");
        fs::create_dir_all(&mixed_dir).unwrap();
        fs::write(mixed_dir.join("session.jsonl"), b"\n").unwrap();
        fs::write(mixed_dir.join("session.jsonl.zstd"), b"frame").unwrap();
        let other = root.path().join(".grok/sessions/events.jsonl.zstd");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, b"frame").unwrap();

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
        assert_eq!(provider("session.v4.jsonl.zstd"), Some("dsh"));
        assert!(provider("session.v3.jsonl.zstd").is_none());
        let skipped = report.results.iter().any(|r| {
            r.decision == DiscoveryDecision::Skipped
                && r.reason.contains("compressed jsonl")
                && r.source.is_none()
                && r.reason.contains("events.jsonl.zstd")
        });
        assert!(skipped, "{:?}", report.results);
        assert!(report.results.iter().any(|r| {
            r.decision == DiscoveryDecision::Skipped
                && r.reason.contains("highest session generation")
        }));
        assert!(report.results.iter().any(|r| {
            r.decision == DiscoveryDecision::Skipped && r.reason.contains("mixes plain and zstd")
        }));
    }

    #[test]
    fn absolute_openclaw_state_dir_keeps_the_openclaw_provider() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("var/data/state");
        let db = state.join("sessions.db");
        fs::create_dir_all(&state).unwrap();
        fs::write(&db, b"not-sqlite").unwrap();
        let cfg = IngestConfig {
            roots: vec![state],
            providers: Some(vec!["openclaw".into()]),
            ..IngestConfig::default()
        };
        let report = discover_sources(&cfg);
        let provider = report.results.iter().find_map(|result| {
            result.source.as_ref().and_then(|source| {
                source
                    .path
                    .ends_with("sessions.db")
                    .then_some(source.provider.as_str())
            })
        });
        assert_eq!(provider, Some("openclaw"));
    }

    #[test]
    fn dsh_bot_home_outside_dot_dsh_is_a_session_log() {
        let root = tempfile::tempdir().unwrap();
        let sessions = root.path().join("var/dsh-home/sessions");
        let current = sessions.join("proj/sess-1/session.v4.jsonl.zstd");
        fs::create_dir_all(current.parent().unwrap()).unwrap();
        fs::write(&current, b"frame").unwrap();
        fs::write(
            current.parent().unwrap().join("session.v3.jsonl.zstd"),
            b"old",
        )
        .unwrap();
        let plain = sessions.join("proj/sess-2/session.jsonl");
        fs::create_dir_all(plain.parent().unwrap()).unwrap();
        fs::write(&plain, b"{}\n").unwrap();
        let cfg = IngestConfig {
            roots: vec![sessions.clone()],
            dsh_roots: vec![sessions],
            ..IngestConfig::default()
        };
        let report = discover_sources(&cfg);
        let included = report
            .results
            .iter()
            .filter(|r| r.decision == DiscoveryDecision::Included)
            .filter_map(|r| r.source.as_ref())
            .map(|s| {
                s.path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert!(
            included.iter().any(|n| n == "session.v4.jsonl.zstd"),
            "{included:?}"
        );
        assert!(
            included.iter().any(|n| n == "session.jsonl"),
            "{included:?}"
        );
        assert!(report.results.iter().any(|r| {
            r.decision == DiscoveryDecision::Skipped
                && r.reason.contains("highest session generation")
        }));
    }

    #[test]
    fn sessions_suffix_keeps_grok_and_prime() {
        let home = tempfile::tempdir().unwrap();
        let grok = home.path().join(".grok/sessions/cwd/sess");
        fs::create_dir_all(&grok).unwrap();
        fs::write(grok.join("events.jsonl"), b"{}\n").unwrap();
        let prime = home.path().join(".prime/agent/sessions");
        fs::create_dir_all(&prime).unwrap();
        fs::write(prime.join("sess.jsonl"), b"{}\n").unwrap();
        let archive = home.path().join(".prime/agent/sessions-archive");
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("old.jsonl"), b"{}\n").unwrap();

        let grok_root = home.path().join(".grok/sessions");
        let grok_report = discover_sources(&IngestConfig {
            roots: vec![grok_root],
            ..IngestConfig::default()
        });
        let grok_hit = grok_report.results.iter().find(|r| {
            r.source
                .as_ref()
                .is_some_and(|s| s.path.ends_with("events.jsonl"))
        });
        let grok_src = grok_hit.and_then(|r| r.source.as_ref()).unwrap();
        assert_eq!(grok_src.provider, "grok");
        assert_eq!(grok_hit.unwrap().decision, DiscoveryDecision::Included);
        assert!(grok_report
            .results
            .iter()
            .all(|r| !r.reason.contains("not a dsh session generation")));

        for (root, name) in [(prime, "sess.jsonl"), (archive, "old.jsonl")] {
            let report = discover_sources(&IngestConfig {
                roots: vec![root],
                ..IngestConfig::default()
            });
            let hit = report
                .results
                .iter()
                .find(|r| r.source.as_ref().is_some_and(|s| s.path.ends_with(name)));
            assert_eq!(
                hit.and_then(|r| r.source.as_ref())
                    .map(|s| s.provider.as_str()),
                Some("prime"),
                "{name} {:?}",
                report.results
            );
            assert_eq!(hit.unwrap().decision, DiscoveryDecision::Included);
        }
    }
}
