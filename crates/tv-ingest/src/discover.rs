//! Discovery: walk roots, classify each file by provider, and decide whether
//! it is ingested, skipped or rejected.

use crate::config::{walk_root_refusal, IngestConfig};
use std::path::Path;
use tv_adapters::registry;
use tv_domain::ids::source_id;
use tv_domain::source::{
    home_dir, make_installation, path_portable, DiscoveryDecision, DiscoveryResult, Installation,
    SourceKind, SourceObject,
};
use tv_store::{confine_path, is_hostile_path};
use walkdir::{DirEntry, WalkDir};

/// Reason prefix for a file no provider claims. See [`is_unrecognized`].
pub const UNRECOGNIZED: &str = "unrecognized";

/// Reason prefix for a root that discovery refuses to walk.
pub const WALK_ROOT_REFUSED: &str = "walk root refused";

pub struct DiscoveryReport {
    pub installation: Installation,
    pub results: Vec<DiscoveryResult>,
}

impl DiscoveryReport {
    /// Files skipped because no provider claims them.
    pub fn unrecognized(&self) -> u64 {
        self.results
            .iter()
            .filter(|r| is_unrecognized(&r.reason))
            .count() as u64
    }
}

/// True when a discovery `reason` marks a file no provider claims.
pub fn is_unrecognized(reason: &str) -> bool {
    reason.starts_with(UNRECOGNIZED)
}

/// Directories that never hold agent traces and can be very large. OpenCode's
/// `snapshot/` (git object stores) is pruned only inside an `opencode` store.
const PRUNED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".cache",
    "__pycache__",
    ".venv",
    "venv",
    ".tox",
];

fn pruned(entry: &DirEntry) -> bool {
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return false;
    }
    let name = entry.file_name().to_string_lossy();
    if PRUNED_DIRS.iter().any(|dir| name.eq_ignore_ascii_case(dir)) {
        return true;
    }
    name == "snapshot"
        && entry
            .path()
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|p| p.eq_ignore_ascii_case("opencode"))
}

/// Walk `cfg.roots` and decide, for every file, whether it is ingested and by
/// which provider, or why it is skipped or rejected. Reads no file contents
/// beyond what classification needs, and writes nothing.
pub fn discover_sources(cfg: &IngestConfig) -> DiscoveryReport {
    let installation = make_installation(cfg.roots.clone());
    let mut results = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();
    let home = home_dir();

    for root in &cfg.roots {
        if !root.exists() {
            results.push(DiscoveryResult {
                source: None,
                decision: DiscoveryDecision::Rejected,
                reason: format!("root does not exist: {}", root.display()),
            });
            continue;
        }
        if let Some(why) = walk_root_refusal(root, home.as_deref()) {
            results.push(DiscoveryResult {
                source: None,
                decision: DiscoveryDecision::Rejected,
                reason: format!(
                    "{WALK_ROOT_REFUSED}: {} ({why}); pass a provider's session \
                     directory such as ~/.claude/projects instead",
                    root.display()
                ),
            });
            continue;
        }
        // Depth 16 covers Claude project/subagent trees and Pi session folders.
        let walk = WalkDir::new(root)
            .follow_links(false)
            .max_depth(16)
            .into_iter()
            .filter_entry(|entry| !pruned(entry));
        for entry in walk {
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
            let rel = path.strip_prefix(root).unwrap_or(path);
            if let Some(r) = classify_file(&installation, path, rel, cfg) {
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

/// Store directories whose names identify a provider, as whole path
/// components; `*` is any one component. The innermost match in a path wins,
/// so a Grok store under `~/code/claude-tools` is Grok. harness-relay keeps
/// Pi Durable state in `<work>/.harness-relay/pi-durable` or, for a bot, in
/// `<state dir>/agent-state/<bot>/pi-durable`. `providers/<id>` is the layout
/// of the committed fixtures.
const STORE_MARKERS: &[(&[&str], &str)] = &[
    (&[".harness-relay", "pi-durable"], "pi-durable"),
    (&["agent-state", "*", "pi-durable"], "pi-durable"),
    (&[".local", "share", "opencode"], "opencode"),
    (&[".local", "share", "goose"], "goose"),
    (&[".claude"], "claude-code"),
    (&[".codex"], "codex"),
    (&[".grok"], "grok"),
    (&[".pi"], "pi"),
    (&[".prime"], "prime"),
    (&[".openclaw"], "openclaw"),
    (&[".hermes"], "hermes"),
    (&[".dsh"], "dsh"),
    (&["providers", "pi"], "pi"),
    (&["providers", "claude-code"], "claude-code"),
    (&["providers", "codex"], "codex"),
    (&["providers", "grok"], "grok"),
    (&["providers", "opencode"], "opencode"),
    (&["providers", "hermes"], "hermes"),
    (&["providers", "openclaw"], "openclaw"),
    (&["providers", "goose"], "goose"),
    (&["providers", "prime"], "prime"),
    (&["providers", "pi-durable"], "pi-durable"),
    (&["providers", "dsh"], "dsh"),
];

/// Provider of the innermost store directory in `dir`, if any.
fn store_marker(dir: &Path) -> Option<&'static str> {
    let parts: Vec<String> = dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    (1..=parts.len()).rev().find_map(|end| {
        STORE_MARKERS.iter().find_map(|(marker, provider)| {
            let marker_len = marker.len();
            let matches = end >= marker_len
                && parts[end - marker_len..end]
                    .iter()
                    .zip(marker.iter())
                    .all(|(part, want)| *want == "*" || part == want);
            matches.then_some(*provider)
        })
    })
}

/// Provider of the store directory that holds `path`, a file under a walk
/// root. The store may sit below the root, straddle it (root
/// `fixtures/providers`, file `prime/s.jsonl`; root `~/.local/share`, file
/// `goose/sessions/sessions.db`), or contain the root (`~/.claude/projects`).
/// Markers are whole components, so a directory merely named for a provider
/// (`~/code/claude-tools`) is not a store, and a store below the root still
/// wins over one above it.
fn file_store(path: &Path) -> Option<&'static str> {
    path.parent().and_then(store_marker)
}

/// `provider` has an adapter that reads `kind`.
fn reads_kind(provider: &str, kind: &SourceKind) -> bool {
    let wanted = match kind {
        SourceKind::JsonlFile => "jsonl_file",
        SourceKind::SqliteDb => "sqlite_db",
    };
    registry::get(provider).is_some_and(|adapter| {
        adapter
            .capabilities()
            .source_kinds
            .iter()
            .any(|k| k == wanted)
    })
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

/// `store` is the file's [`file_store`].
fn dsh_tree(path_l: &str, store: Option<&str>, cfg: &IngestConfig) -> bool {
    if store == Some("dsh") {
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
    let (base, zstd) = match name.strip_suffix(".jsonl.zstd") {
        Some(base) => (base, true),
        None => (name.strip_suffix(".jsonl")?, false),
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

fn dsh_file(
    path: &Path,
    name: &str,
    path_l: &str,
    store: Option<&str>,
    cfg: &IngestConfig,
) -> DshFile {
    if !dsh_tree(path_l, store, cfg) {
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

fn goose_sessions_db(name: &str, path_l: &str) -> bool {
    name == "sessions.db" && path_l.contains("/goose/sessions/sessions.db")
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

/// Provider named by the path below the root, for a file no store directory
/// claims. A Prime path always has a `.prime` store, so Prime has no rule here.
fn heuristic_provider(name: &str, rel_l: &str, kind: &SourceKind) -> Option<&'static str> {
    let provider = match kind {
        SourceKind::JsonlFile => {
            if rel_l.contains("claude") {
                "claude-code"
            } else if rel_l.contains("codex") || name.starts_with("rollout-") {
                "codex"
            } else if rel_l.contains("grok") {
                "grok"
            } else if rel_l.contains("/.pi/") || rel_l.contains("/pi/") {
                "pi"
            } else if rel_l.contains("openclaw") {
                "openclaw"
            } else {
                return None;
            }
        }
        SourceKind::SqliteDb => {
            if name == "opencode.db" || (name.ends_with(".db") && rel_l.contains("opencode")) {
                "opencode"
            } else if name == "state.db" || (rel_l.contains("hermes") && name.ends_with(".db")) {
                "hermes"
            } else if rel_l.contains("/pi-durable/sessions/") {
                "pi-durable"
            } else if goose_sessions_db(name, rel_l) {
                "goose"
            } else if rel_l.contains("openclaw") {
                "openclaw"
            } else if rel_l.contains("opencode") {
                "opencode"
            } else if rel_l.contains("hermes") {
                "hermes"
            } else {
                return None;
            }
        }
    };
    Some(provider)
}

/// The file's store, when its adapter reads this kind. Goose keeps its
/// sessions in one named database.
fn marker_provider(
    name: &str,
    store: Option<&'static str>,
    kind: &SourceKind,
) -> Option<&'static str> {
    store
        .filter(|provider| reads_kind(provider, kind))
        .filter(|provider| *provider != "goose" || name == "sessions.db")
}

fn skipped(reason: String) -> Option<DiscoveryResult> {
    Some(DiscoveryResult {
        source: None,
        decision: DiscoveryDecision::Skipped,
        reason,
    })
}

/// `rel` is `path` below its walk root. Classification reads the file's
/// store directory ([`file_store`]), then name heuristics on `rel`, never
/// substrings of the absolute path: a Grok or Pi store under
/// `~/code/claude-tools` is not Claude Code.
fn classify_file(
    installation: &Installation,
    path: &Path,
    rel: &Path,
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
    let rel_l = format!(
        "/{}",
        rel.to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase()
    );
    // dsh's authoritative log is the highest canonical generation in one
    // session directory. Other compressed JSONL, including gzip and `.zst`,
    // is still not a session source.
    let store = file_store(path);
    let dsh = dsh_file(path, &name, &path_l, store, cfg);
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

    let kind = if zstd_dsh || plain_dsh || name.ends_with(".jsonl") {
        SourceKind::JsonlFile
    } else if name.ends_with(".sqlite") || name.ends_with(".sqlite3") || name.ends_with(".db") {
        SourceKind::SqliteDb
    } else {
        return None;
    };
    let forced = forced_provider(path, cfg);
    let found = if zstd_dsh || plain_dsh {
        Some("dsh")
    } else if let Some(forced) = forced {
        reads_kind(forced, &kind).then_some(forced)
    } else {
        marker_provider(&name, store, &kind).or_else(|| heuristic_provider(&name, &rel_l, &kind))
    };
    let provider = match (found, forced) {
        (Some(provider), _) => provider,
        (None, Some(forced)) => {
            return skipped(format!(
                "{UNRECOGNIZED}: {} is not a {forced} source",
                path.display()
            ));
        }
        (None, None) if cfg.include_unrecognized => match kind {
            SourceKind::JsonlFile => "reference",
            SourceKind::SqliteDb => "reference-sqlite",
        },
        (None, None) => {
            return skipped(format!(
                "{UNRECOGNIZED}: no provider matched {}; pass --include-unrecognized \
                 to ingest it with the generic reference adapter",
                path.display()
            ));
        }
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
    // root.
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

    fn providers_by_file(report: &super::DiscoveryReport) -> Vec<(String, String)> {
        let mut got: Vec<(String, String)> = report
            .results
            .iter()
            .filter_map(|r| r.source.as_ref())
            .map(|s| {
                (
                    s.path.file_name().unwrap().to_string_lossy().into_owned(),
                    s.provider.clone(),
                )
            })
            .collect();
        got.sort();
        got
    }

    fn touch(path: &std::path::Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"{}\n").unwrap();
    }

    /// The path below the root decides, not the absolute path. A Grok or Pi
    /// store under a directory named for Claude keeps its provider.
    #[test]
    fn a_store_under_a_claude_named_directory_keeps_its_provider() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("code/claude-tools");
        touch(&project.join(".grok/sessions/cwd/s1/events.jsonl"));
        touch(&project.join(".pi/agent/sessions/--x--/pi-in-project.jsonl"));
        let report = discover_sources(&IngestConfig {
            roots: vec![project.clone()],
            ..IngestConfig::default()
        });
        assert_eq!(
            providers_by_file(&report),
            vec![
                ("events.jsonl".to_string(), "grok".to_string()),
                ("pi-in-project.jsonl".to_string(), "pi".to_string()),
            ]
        );

        // A session directory named after a Claude project stays Pi or Codex.
        let pi_root = home.path().join(".pi/agent/sessions");
        touch(&pi_root.join("--Users-me-code-claude-tools--/pi.jsonl"));
        let codex_root = home.path().join(".codex/sessions");
        touch(&codex_root.join("claude-notes/rollout-1.jsonl"));
        let report = discover_sources(&IngestConfig {
            roots: vec![pi_root, codex_root],
            ..IngestConfig::default()
        });
        assert_eq!(
            providers_by_file(&report),
            vec![
                ("pi.jsonl".to_string(), "pi".to_string()),
                ("rollout-1.jsonl".to_string(), "codex".to_string()),
            ]
        );
    }

    /// Provider of `file` when `root` is walked with default settings.
    fn provider_from(root: &std::path::Path, file: &std::path::Path) -> Option<String> {
        let report = discover_sources(&IngestConfig {
            roots: vec![root.to_path_buf()],
            ..IngestConfig::default()
        });
        report
            .results
            .iter()
            .filter(|r| r.decision == DiscoveryDecision::Included)
            .filter_map(|r| r.source.as_ref())
            .find(|s| s.path == file)
            .map(|s| s.provider.clone())
    }

    /// Each provider's conventional store, under a fake home, classifies as
    /// that provider whether the root is the store itself or any directory
    /// above it, without `--provider` or `--include-unrecognized`. A store
    /// marker may straddle the root (`~/.local/share` + `goose/...`).
    #[test]
    fn conventional_stores_classify_from_the_store_and_every_parent() {
        use crate::config::{conventional_rels, ENROLLABLE_PROVIDERS};
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        // A file each adapter reads, by path below its store directory.
        let samples: &[(&str, &str)] = &[
            ("pi", "--Users-me-proj--/s.jsonl"),
            ("claude-code", "-Users-me-proj/s.jsonl"),
            ("codex", "2026/01/02/rollout-1.jsonl"),
            ("grok", "cwd/s1/events.jsonl"),
            ("opencode", "data.db"),
            ("hermes", "state.db"),
            ("openclaw", "agents/main/sessions/s.jsonl"),
            ("goose", "sessions.db"),
            ("prime", "s.jsonl"),
            ("pi-durable", "hr-1.sqlite"),
            ("dsh", "proj/sess-1/session.jsonl"),
        ];
        let mut cases = Vec::new();
        for provider in ENROLLABLE_PROVIDERS {
            let sample = samples
                .iter()
                .find(|(id, _)| id == provider)
                .unwrap_or_else(|| panic!("no sample file for {provider}"))
                .1;
            for rel in conventional_rels(provider) {
                cases.push((home.join(rel), sample, *provider));
            }
        }
        // Stores outside CONVENTIONAL: OpenClaw SQLite, and harness-relay's
        // per-bot Pi Durable state, in the default and a custom state dir.
        cases.push((home.join(".openclaw/state"), "main.sqlite", "openclaw"));
        for state in [".harness-relay", "srv/relay-state"] {
            let store = home
                .join(state)
                .join("agent-state/bot-a/pi-durable/sessions");
            cases.push((store, "hr-2.sqlite", "pi-durable"));
        }
        for (store, sample, _) in &cases {
            touch(&store.join(sample));
        }

        for (store, sample, provider) in &cases {
            let file = store.join(sample);
            let mut root = store.as_path();
            loop {
                assert_eq!(
                    provider_from(root, &file).as_deref(),
                    Some(*provider),
                    "{} from root {}",
                    file.display(),
                    root.display()
                );
                if root == home {
                    break;
                }
                root = root.parent().unwrap();
            }
        }

        let whole = discover_sources(&IngestConfig {
            roots: vec![home.to_path_buf()],
            ..IngestConfig::default()
        });
        assert_eq!(whole.unrecognized(), 0, "{:?}", whole.results);
    }

    /// Files no provider claims are counted and skipped, not ingested by the
    /// generic adapters, unless the pass opts in.
    #[test]
    fn unrecognized_files_are_counted_and_skipped_unless_opted_in() {
        let root = tempfile::tempdir().unwrap();
        touch(&root.path().join("notes/log.jsonl"));
        touch(&root.path().join("data/app.db"));
        let report = discover_sources(&IngestConfig {
            roots: vec![root.path().to_path_buf()],
            ..IngestConfig::default()
        });
        assert_eq!(report.unrecognized(), 2);
        assert!(providers_by_file(&report).is_empty());
        assert!(report.results.iter().all(|r| {
            r.decision == DiscoveryDecision::Skipped && r.reason.contains("--include-unrecognized")
        }));

        let report = discover_sources(&IngestConfig {
            roots: vec![root.path().to_path_buf()],
            include_unrecognized: true,
            ..IngestConfig::default()
        });
        assert_eq!(report.unrecognized(), 0);
        assert_eq!(
            providers_by_file(&report),
            vec![
                ("app.db".to_string(), "reference-sqlite".to_string()),
                ("log.jsonl".to_string(), "reference".to_string()),
            ]
        );
    }

    #[test]
    fn a_forced_provider_skips_files_its_adapter_cannot_read() {
        let root = tempfile::tempdir().unwrap();
        touch(&root.path().join("session.jsonl"));
        touch(&root.path().join("other.db"));
        let report = discover_sources(&IngestConfig {
            roots: vec![root.path().to_path_buf()],
            providers: Some(vec!["pi".into()]),
            ..IngestConfig::default()
        });
        assert_eq!(
            providers_by_file(&report),
            vec![("session.jsonl".to_string(), "pi".to_string())]
        );
        assert!(report
            .results
            .iter()
            .any(|r| r.reason.contains("is not a pi source")));
    }

    #[test]
    fn heavy_non_trace_directories_are_not_walked() {
        let root = tempfile::tempdir().unwrap();
        let sessions = root.path().join(".pi/agent/sessions");
        touch(&sessions.join("kept.jsonl"));
        touch(&sessions.join("node_modules/pkg/dropped.jsonl"));
        touch(&sessions.join(".git/dropped.jsonl"));
        let opencode = root.path().join(".local/share/opencode");
        touch(&opencode.join("snapshot/proj/objects/dropped.db"));
        let report = discover_sources(&IngestConfig {
            roots: vec![sessions, opencode],
            ..IngestConfig::default()
        });
        assert_eq!(
            providers_by_file(&report),
            vec![("kept.jsonl".to_string(), "pi".to_string())]
        );
        assert!(report.results.iter().all(|r| !r.reason.contains("dropped")));
    }

    #[test]
    fn home_its_ancestors_and_mount_points_are_not_walk_roots() {
        use crate::config::walk_root_refusal;
        let home = tempfile::tempdir().unwrap();
        let inside = home.path().join(".claude/projects");
        fs::create_dir_all(&inside).unwrap();
        let home = home.path();
        assert_eq!(
            walk_root_refusal(home, Some(home)),
            Some("it is the home directory")
        );
        assert_eq!(
            walk_root_refusal(home.parent().unwrap(), Some(home)),
            Some("it contains the home directory")
        );
        assert!(walk_root_refusal(std::path::Path::new("/"), Some(home)).is_some());
        assert!(walk_root_refusal(std::path::Path::new("/"), None).is_some());
        assert_eq!(walk_root_refusal(&inside, Some(home)), None);
    }
}
