use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// The conventional store location(s) for one provider, restricted to those
/// that exist on this machine.
///
/// Used by `context-pack --refresh` to ingest **only the origin providers'**
/// stores, so refreshing a `pi` origin never walks an unrelated 80 GB tree.
/// OpenCode also includes each harness-relay bot's own OpenCode home, because
/// those sessions are not under `~/.local/share/opencode`. Pi Durable sessions
/// live under the turn's work directory, including each bot `assistant_root`.
/// OpenClaw also includes `<assistant_root>/.openclaw` and an absolute
/// `[openclaw] state_dir` from `~/.harness-relay/bots/*.toml` when that
/// directory exists. Retired profile directories are not scanned.
pub fn provider_roots(provider: &str) -> Vec<PathBuf> {
    match home_dir() {
        Some(home) => provider_roots_in(&home, provider),
        None => Vec::new(),
    }
}

/// Testable core of [`provider_roots`] against an explicit home directory.
fn provider_roots_in(home: &Path, provider: &str) -> Vec<PathBuf> {
    let rel: &[&str] = match provider {
        "pi" => &[".pi"],
        "claude" | "claude-code" => &[".claude"],
        "codex" => &[".codex"],
        // Narrow to the session tree: a live ~/.grok can hold tens of GB of
        // unrelated caches, and discovery walks the whole root.
        "grok" => &[".grok/sessions"],
        "hermes" => &[".hermes"],
        "opencode" | "opencode2" => &[".local/share/opencode"],
        "openclaw" => &[".openclaw"],
        "goose" => &[".local/share/goose/sessions"],
        "prime" => &[".prime/agent/sessions", ".prime/agent/sessions-archive"],
        "dsh" => &[".dsh/sessions"],
        "pi-durable" => &[".harness-relay/pi-durable/sessions"],
        _ => return Vec::new(),
    };
    let mut roots: Vec<PathBuf> = rel
        .iter()
        .map(|c| home.join(c))
        .filter(|p| p.exists())
        .collect();
    if provider == "opencode" || provider == "opencode2" {
        push_new(
            &mut roots,
            dirs_under(
                &assistant_roots(home),
                &[".home/.local/share/opencode", ".local/share/opencode"],
            ),
        );
    }
    if provider == "pi-durable" {
        push_new(
            &mut roots,
            dirs_under(
                &assistant_roots(home),
                &[".harness-relay/pi-durable/sessions"],
            ),
        );
    }
    if provider == "dsh" {
        push_new(&mut roots, dsh_session_roots(home));
    }
    if provider == "openclaw" {
        push_new(
            &mut roots,
            dirs_under(&assistant_roots(home), &[".openclaw"]),
        );
        push_new(&mut roots, openclaw_state_dirs(home));
    }
    roots
}

/// Absolute `[openclaw] state_dir` values from bot profiles, when that directory exists.
fn openclaw_state_dirs(home: &Path) -> Vec<PathBuf> {
    let bots = home.join(".harness-relay").join("bots");
    let Ok(entries) = std::fs::read_dir(&bots) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for state_dir in openclaw_state_dirs_from_profile(&text) {
            if state_dir.is_dir() && !roots.contains(&state_dir) {
                roots.push(state_dir);
            }
        }
    }
    roots.sort();
    roots
}

/// `state_dir` assignments inside an `[openclaw]` table. Other sections are ignored.
fn openclaw_state_dirs_from_profile(text: &str) -> Vec<PathBuf> {
    let mut section = String::new();
    let mut dirs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                section = rest[..end].trim().to_string();
            }
            continue;
        }
        if section != "openclaw" {
            continue;
        }
        let Some(rest) = line.strip_prefix("state_dir") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let Some(end) = quoted.find('"') else {
                continue;
            };
            &quoted[..end]
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            let Some(end) = quoted.find('\'') else {
                continue;
            };
            &quoted[..end]
        } else {
            rest.split_whitespace().next().unwrap_or("")
        };
        if !value.is_empty() {
            dirs.push(PathBuf::from(value));
        }
    }
    dirs
}

/// `<DSH_HOME>/sessions` from `[dsh] home` in bot profiles, when that directory exists.
fn dsh_session_roots(home: &Path) -> Vec<PathBuf> {
    let bots = home.join(".harness-relay").join("bots");
    let Ok(entries) = std::fs::read_dir(&bots) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for dsh_home in dsh_homes_from_profile(&text) {
            let sessions = dsh_home.join("sessions");
            if sessions.is_dir() && !roots.contains(&sessions) {
                roots.push(sessions);
            }
        }
    }
    roots.sort();
    roots
}

/// `home` assignments inside a `[dsh]` table. Other sections are ignored.
fn dsh_homes_from_profile(text: &str) -> Vec<PathBuf> {
    let mut section = String::new();
    let mut homes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                section = rest[..end].trim().to_string();
            }
            continue;
        }
        if section != "dsh" {
            continue;
        }
        let Some(rest) = line.strip_prefix("home") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let Some(end) = quoted.find('"') else {
                continue;
            };
            &quoted[..end]
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            let Some(end) = quoted.find('\'') else {
                continue;
            };
            &quoted[..end]
        } else {
            rest.split_whitespace().next().unwrap_or("")
        };
        if !value.is_empty() {
            homes.push(PathBuf::from(value));
        }
    }
    homes
}

fn push_new(roots: &mut Vec<PathBuf>, extra: Vec<PathBuf>) {
    for path in extra {
        if !roots.contains(&path) {
            roots.push(path);
        }
    }
}

/// Existing directories `base/rel` for each assistant root.
fn dirs_under(bases: &[PathBuf], rels: &[&str]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for base in bases {
        for rel in rels {
            let candidate = base.join(rel);
            if candidate.is_dir() && !roots.contains(&candidate) {
                roots.push(candidate);
            }
        }
    }
    roots.sort();
    roots
}

/// `assistant_root` values from `~/.harness-relay/bots/*.toml` only.
fn assistant_roots(home: &Path) -> Vec<PathBuf> {
    let bots = home.join(".harness-relay").join("bots");
    let Ok(entries) = std::fs::read_dir(&bots) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for assistant_root in assistant_roots_from_profile(&text) {
            if !roots.contains(&assistant_root) {
                roots.push(assistant_root);
            }
        }
    }
    roots.sort();
    roots
}

/// `assistant_root` assignments in one bot profile. Comments are ignored.
fn assistant_roots_from_profile(text: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("assistant_root") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let Some(end) = quoted.find('"') else {
                continue;
            };
            &quoted[..end]
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            let Some(end) = quoted.find('\'') else {
                continue;
            };
            &quoted[..end]
        } else {
            rest.split_whitespace().next().unwrap_or("")
        };
        if !value.is_empty() {
            roots.push(PathBuf::from(value));
        }
    }
    roots
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestConfig {
    pub roots: Vec<PathBuf>,
    pub providers: Option<Vec<String>>,
    pub batch_size: usize,
    pub inline_threshold: usize,
    pub fail_fast: bool,
    pub max_record_bytes: usize,
    /// Reset source cursors to start. Also lifts active tombstones for re-observed
    /// raw ids (explicit privacy override — JOE-1422).
    pub force_rescan: bool,
    /// Provider ids to skip at discovery (case-insensitive). Also loadable from
    /// vault_config key `exclude_providers` (JSON array or comma-separated).
    pub exclude_providers: Vec<String>,
    /// Substring path exclusions (case-insensitive). Also loadable from
    /// vault_config key `exclude_path_substrings` (JSON array or comma-separated).
    pub exclude_path_substrings: Vec<String>,
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            roots: vec![],
            providers: None,
            batch_size: 64,
            inline_threshold: 64 * 1024,
            fail_fast: false,
            max_record_bytes: 16 * 1024 * 1024,
            force_rescan: false,
            exclude_providers: vec![],
            exclude_path_substrings: vec![],
        }
    }
}

impl IngestConfig {
    /// Merge exclusion policy from vault_config values (CLI flags win if already set).
    pub fn merge_exclusions_from_vault(
        &mut self,
        exclude_providers: Option<&str>,
        exclude_paths: Option<&str>,
    ) {
        if self.exclude_providers.is_empty() {
            self.exclude_providers = parse_string_list(exclude_providers.unwrap_or(""));
        }
        if self.exclude_path_substrings.is_empty() {
            self.exclude_path_substrings = parse_string_list(exclude_paths.unwrap_or(""));
        }
    }

    pub fn path_excluded(&self, path: &Path) -> Option<String> {
        let s = path.to_string_lossy().to_ascii_lowercase();
        for needle in &self.exclude_path_substrings {
            let n = needle.to_ascii_lowercase();
            if !n.is_empty() && s.contains(&n) {
                return Some(format!("path matches exclude_path_substrings: {needle}"));
            }
        }
        None
    }

    pub fn provider_excluded(&self, provider: &str) -> bool {
        let p = provider.to_ascii_lowercase();
        self.exclude_providers
            .iter()
            .any(|x| x.to_ascii_lowercase() == p)
    }
}

fn parse_string_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return vec![];
    }
    if let Ok(v) = serde_json::from_str::<Vec<String>>(raw) {
        return v
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_roots_map_providers_and_filter_to_existing() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".pi")).unwrap();
        std::fs::create_dir_all(home.path().join(".local/share/opencode")).unwrap();
        assert_eq!(
            provider_roots_in(home.path(), "pi"),
            vec![home.path().join(".pi")]
        );
        assert_eq!(
            provider_roots_in(home.path(), "opencode2"),
            vec![home.path().join(".local/share/opencode")]
        );
        // A provider whose store does not exist yields nothing.
        assert!(provider_roots_in(home.path(), "codex").is_empty());
        // Unknown providers are inert.
        assert!(provider_roots_in(home.path(), "not-a-provider").is_empty());
    }

    #[test]
    fn opencode_refresh_includes_harness_relay_bot_homes() {
        let home = tempfile::tempdir().unwrap();
        let desktop = home.path().join(".local/share/opencode");
        std::fs::create_dir_all(&desktop).unwrap();
        let bot = home.path().join("agents/opencode");
        let bot_store = bot.join(".home/.local/share/opencode");
        std::fs::create_dir_all(&bot_store).unwrap();
        let other = home.path().join("agents/other");
        std::fs::create_dir_all(other.join(".local/share/opencode")).unwrap();
        let missing = home.path().join("agents/absent");
        let bots = home.path().join(".harness-relay/bots");
        std::fs::create_dir_all(&bots).unwrap();
        std::fs::write(
            bots.join("opencode.toml"),
            format!(
                "agent = \"opencode\"\nassistant_root = \"{}\"\n",
                bot.display()
            ),
        )
        .unwrap();
        std::fs::write(
            bots.join("other.toml"),
            format!("assistant_root = '{}'\n", other.display()),
        )
        .unwrap();
        std::fs::write(
            bots.join("absent.toml"),
            format!(
                "# assistant_root = \"/should/not/count\"\nassistant_root = \"{}\"\n",
                missing.display()
            ),
        )
        .unwrap();
        std::fs::create_dir_all(home.path().join(".harness-relay/bots.retired")).unwrap();
        std::fs::write(
            home.path().join(".harness-relay/bots.retired/old.toml"),
            "assistant_root = \"/retired/opencode\"\n",
        )
        .unwrap();

        let roots = provider_roots_in(home.path(), "opencode");
        assert!(roots.contains(&desktop), "{roots:?}");
        assert!(roots.contains(&bot_store), "{roots:?}");
        assert!(
            roots.contains(&other.join(".local/share/opencode")),
            "{roots:?}"
        );
        assert_eq!(roots.len(), 3, "{roots:?}");
        assert_eq!(provider_roots_in(home.path(), "opencode2"), roots);
        assert_eq!(provider_roots_in(home.path(), "pi"), Vec::<PathBuf>::new());
    }

    #[test]
    fn refresh_roots_cover_goose_prime_dsh_and_pi_durable() {
        let home = tempfile::tempdir().unwrap();
        let goose = home.path().join(".local/share/goose/sessions");
        let prime = home.path().join(".prime/agent/sessions");
        let archive = home.path().join(".prime/agent/sessions-archive");
        let dsh = home.path().join(".dsh/sessions");
        let bot_dsh_home = home.path().join("var/dsh-home");
        let bot_dsh = bot_dsh_home.join("sessions");
        let bot = home.path().join("agents/opencode");
        let bot_pi = bot.join(".harness-relay/pi-durable/sessions");
        for dir in [&goose, &prime, &archive, &dsh, &bot_pi, &bot_dsh] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let bots = home.path().join(".harness-relay/bots");
        std::fs::create_dir_all(&bots).unwrap();
        std::fs::write(
            bots.join("opencode.toml"),
            format!(
                "assistant_root = \"{}\"\n\n[dsh]\nhome = \"{}\"\n",
                bot.display(),
                bot_dsh_home.display()
            ),
        )
        .unwrap();

        assert_eq!(provider_roots_in(home.path(), "goose"), vec![goose]);
        assert_eq!(
            provider_roots_in(home.path(), "prime"),
            vec![prime, archive]
        );
        let dsh_roots = provider_roots_in(home.path(), "dsh");
        assert!(dsh_roots.contains(&dsh), "{dsh_roots:?}");
        assert!(dsh_roots.contains(&bot_dsh), "{dsh_roots:?}");
        assert_eq!(dsh_roots.len(), 2, "{dsh_roots:?}");
        let pi = provider_roots_in(home.path(), "pi-durable");
        assert!(pi.contains(&bot_pi), "{pi:?}");
        assert_eq!(pi.len(), 1, "{pi:?}");
    }

    #[test]
    fn openclaw_refresh_includes_bot_state_dirs() {
        let home = tempfile::tempdir().unwrap();
        let desktop = home.path().join(".openclaw");
        std::fs::create_dir_all(&desktop).unwrap();
        let bot = home.path().join("agents/opencode");
        let bot_state = bot.join(".openclaw");
        std::fs::create_dir_all(&bot_state).unwrap();
        let custom = home.path().join("var/openclaw-state");
        std::fs::create_dir_all(&custom).unwrap();
        let retired_state = home.path().join("retired-state");
        std::fs::create_dir_all(&retired_state).unwrap();
        let bots = home.path().join(".harness-relay/bots");
        std::fs::create_dir_all(&bots).unwrap();
        std::fs::write(
            bots.join("opencode.toml"),
            format!("assistant_root = \"{}\"\n", bot.display()),
        )
        .unwrap();
        std::fs::write(
            bots.join("custom.toml"),
            format!(
                "assistant_root = \"{}\"\n\n[openclaw]\nstate_dir = \"{}\"\n",
                home.path().join("agents/custom").display(),
                custom.display()
            ),
        )
        .unwrap();
        std::fs::create_dir_all(home.path().join(".harness-relay/bots.retired")).unwrap();
        std::fs::write(
            home.path().join(".harness-relay/bots.retired/old.toml"),
            format!(
                "assistant_root = \"/retired/openclaw\"\n\n[openclaw]\nstate_dir = \"{}\"\n",
                retired_state.display()
            ),
        )
        .unwrap();

        let roots = provider_roots_in(home.path(), "openclaw");
        assert!(roots.contains(&desktop), "{roots:?}");
        assert!(roots.contains(&bot_state), "{roots:?}");
        assert!(roots.contains(&custom), "{roots:?}");
        assert!(!roots.contains(&retired_state), "{roots:?}");
        assert_eq!(roots.len(), 3, "{roots:?}");
        assert_eq!(provider_roots_in(home.path(), "pi"), Vec::<PathBuf>::new());
    }

    #[test]
    fn path_and_provider_exclusions() {
        let mut cfg = IngestConfig::default();
        cfg.merge_exclusions_from_vault(Some(r#"["OpenClaw","pi"]"#), Some("scratch,/tmp/x"));
        assert!(cfg.provider_excluded("openclaw"));
        assert!(cfg.provider_excluded("PI"));
        assert!(!cfg.provider_excluded("claude-code"));
        assert!(cfg
            .path_excluded(Path::new("/home/u/scratch/session.jsonl"))
            .is_some());
        assert!(cfg.path_excluded(Path::new("/tmp/x/a.jsonl")).is_some());
        assert!(cfg
            .path_excluded(Path::new("/home/u/.claude/projects/a.jsonl"))
            .is_none());
    }
}
