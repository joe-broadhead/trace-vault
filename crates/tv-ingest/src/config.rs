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
        // unrelated caches (e.g. startrace-engineering), and discovery walks
        // the whole root.
        "grok" => &[".grok/sessions"],
        "hermes" => &[".hermes"],
        "opencode" | "opencode2" => &[".local/share/opencode"],
        "openclaw" => &[".openclaw"],
        _ => return Vec::new(),
    };
    rel.iter()
        .map(|c| home.join(c))
        .filter(|p| p.exists())
        .collect()
}

/// Every well-known agent-store location that exists on this machine, in a
/// stable order.
///
/// Paths are only candidates: discovery classifies each file by provider, so a
/// root that holds nothing relevant is a no-op. Note some roots are very large
/// (an active `~/.grok` or `~/.local/share/opencode` can be multi-GB), which is
/// why `sync` prefers `provider_roots` for a specific origin and the vault's own
/// recorded roots over this full list.
pub fn default_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for provider in [
        "pi",
        "claude-code",
        "codex",
        "grok",
        "hermes",
        "opencode",
        "openclaw",
    ] {
        for root in provider_roots(provider) {
            if !out.contains(&root) {
                out.push(root);
            }
        }
    }
    out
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
