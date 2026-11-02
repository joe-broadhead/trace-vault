use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Bot profiles. `HARNESS_RELAY_BOTS_DIR` overrides `~/.harness-relay/bots`
/// when that directory exists, so a non-default gateway layout is visible.
fn bots_dir(home: &Path) -> PathBuf {
    if let Some(path) = configured_bots_dir() {
        if path.is_dir() {
            return path;
        }
    }
    home.join(".harness-relay").join("bots")
}

fn configured_bots_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = BOTS_DIR_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return Some(path);
    }
    std::env::var_os("HARNESS_RELAY_BOTS_DIR").map(PathBuf::from)
}

fn hermes_extra_root() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = HERMES_HOME_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return Some(path);
    }
    std::env::var_os("HERMES_HOME").map(PathBuf::from)
}

#[cfg(test)]
thread_local! {
    static BOTS_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static HERMES_HOME_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// `~/rest` is the home directory. `~user` is left unchanged.
fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/") {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// Why `path` must not be walked, or `None`.
///
/// Home, any directory that contains home, and a filesystem mount point
/// (including `/` or a drive root) are refused after canonicalize. A walk of
/// one of these would read far more than agent traces.
pub fn walk_root_refusal(path: &Path, home: Option<&Path>) -> Option<&'static str> {
    let canon = path.canonicalize().ok()?;
    if let Some(home) = home.and_then(|home| home.canonicalize().ok()) {
        if canon == home {
            return Some("it is the home directory");
        }
        if home.starts_with(&canon) {
            return Some("it contains the home directory");
        }
    }
    if is_mount_point(&canon) {
        return Some("it is a filesystem mount point");
    }
    None
}

#[cfg(unix)]
fn is_mount_point(canon: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = canon.parent() else {
        return true;
    };
    match (std::fs::metadata(canon), std::fs::metadata(parent)) {
        (Ok(dir), Ok(up)) => dir.dev() != up.dev(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_mount_point(canon: &Path) -> bool {
    canon.parent().is_none()
}

/// A walk root is an existing directory that [`walk_root_refusal`] accepts,
/// so a dsh `home = "/"` cannot become a walk of `/sessions`.
fn accept_walk_root(path: &Path, home: &Path) -> bool {
    path.is_dir() && path.canonicalize().is_ok() && walk_root_refusal(path, Some(home)).is_none()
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

/// Providers enroll may name. Canonical ids only.
/// `claude` and `opencode2` are accepted on input and stored as
/// `claude-code` and `opencode`. `generic` and `generic_cli` are ignored
/// and do not produce a root or an error.
pub const ENROLLABLE_PROVIDERS: &[&str] = &[
    "pi",
    "claude-code",
    "codex",
    "grok",
    "opencode",
    "hermes",
    "openclaw",
    "goose",
    "prime",
    "pi-durable",
    "dsh",
];

// Each provider's session directory, not its whole home: a live ~/.grok or
// ~/.claude holds caches, plugins, and prompt history next to the sessions.
const CONVENTIONAL: &[(&str, &str, &[&str])] = &[
    ("pi", "GA", &[".pi/agent/sessions"]),
    ("claude-code", "GA", &[".claude/projects"]),
    (
        "codex",
        "Supported",
        &[".codex/sessions", ".codex/archived_sessions"],
    ),
    ("grok", "GA", &[".grok/sessions"]),
    ("opencode", "GA", &[".local/share/opencode"]),
    ("hermes", "Supported", &[".hermes"]),
    ("openclaw", "Supported", &[".openclaw"]),
    ("goose", "Supported", &[".local/share/goose/sessions"]),
    (
        "prime",
        "Supported",
        &[".prime/agent/sessions", ".prime/agent/sessions-archive"],
    ),
    (
        "pi-durable",
        "Supported",
        &[".harness-relay/pi-durable/sessions"],
    ),
    ("dsh", "Supported", &[".dsh/sessions"]),
];

/// Whole-home roots earlier releases enrolled. A tracked root at one of these
/// paths is not re-added as an operator root; the session directory above
/// replaces it.
const LEGACY_CONVENTIONAL: &[&str] = &[".pi", ".claude", ".codex"];

/// Case-sensitive. `canonical_enroll_id` lowercases before calling this.
fn provider_alias(provider: &str) -> &str {
    match provider {
        "claude" => "claude-code",
        "opencode2" => "opencode",
        other => other,
    }
}

fn conventional_rels(provider: &str) -> &'static [&'static str] {
    let id = provider_alias(provider);
    CONVENTIONAL
        .iter()
        .find(|row| row.0 == id)
        .map(|row| row.2)
        .unwrap_or(&[])
}

fn support_class(provider: &str) -> &'static str {
    CONVENTIONAL
        .iter()
        .find(|row| row.0 == provider)
        .map(|row| row.1)
        .unwrap_or("operator")
}

/// Testable core of [`provider_roots`] against an explicit home directory.
fn provider_roots_in(home: &Path, provider: &str) -> Vec<PathBuf> {
    let rel = conventional_rels(provider);
    if rel.is_empty() {
        return Vec::new();
    }
    let mut roots: Vec<PathBuf> = rel
        .iter()
        .map(|c| home.join(c))
        .filter(|p| accept_walk_root(p, home))
        .collect();
    if provider_alias(provider) == "hermes" {
        if let Some(path) = hermes_extra_root() {
            if accept_walk_root(&path, home) && !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    if matches!(
        provider_alias(provider),
        "opencode" | "pi-durable" | "dsh" | "openclaw"
    ) {
        push_new(
            &mut roots,
            bot_extra_dirs(home, &assistant_roots(home), provider),
        );
    }
    roots
}

/// Bot stores for one provider. `assistants` is the caller's `assistant_roots`.
fn bot_extra_dirs(home: &Path, assistants: &[PathBuf], provider: &str) -> Vec<PathBuf> {
    match provider_alias(provider) {
        "opencode" => dirs_under(
            home,
            assistants,
            &[".home/.local/share/opencode", ".local/share/opencode"],
        ),
        "pi-durable" => dirs_under(home, assistants, &[".harness-relay/pi-durable/sessions"]),
        "dsh" => dsh_session_roots(home),
        "openclaw" => {
            let mut roots = dirs_under(home, assistants, &[".openclaw"]);
            push_new(&mut roots, openclaw_state_dirs(home));
            roots
        }
        _ => Vec::new(),
    }
}

/// Absolute `[openclaw] state_dir` values from bot profiles, when that directory exists.
fn openclaw_state_dirs(home: &Path) -> Vec<PathBuf> {
    let bots = bots_dir(home);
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
            if accept_walk_root(&state_dir, home) && !roots.contains(&state_dir) {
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
    let bots = bots_dir(home);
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
            let dsh_home = expand_tilde(&dsh_home, home);
            // Refuse the home itself before joining `sessions`, so `home = "/"`
            // cannot become a walk of `/sessions`.
            if !accept_walk_root(&dsh_home, home) {
                continue;
            }
            let sessions = dsh_home.join("sessions");
            if accept_walk_root(&sessions, home) && !roots.contains(&sessions) {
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
/// The walk check is against the user home, not the assistant root:
/// a store that canonicalizes to `$HOME` or `/` is not a root.
fn dirs_under(home: &Path, bases: &[PathBuf], rels: &[&str]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for base in bases {
        for rel in rels {
            let candidate = base.join(rel);
            if accept_walk_root(&candidate, home) && !roots.contains(&candidate) {
                roots.push(candidate);
            }
        }
    }
    roots.sort();
    roots
}

/// `assistant_root` values from `~/.harness-relay/bots/*.toml` only.
fn assistant_roots(home: &Path) -> Vec<PathBuf> {
    let bots = bots_dir(home);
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
            let assistant_root = expand_tilde(&assistant_root, home);
            if accept_walk_root(&assistant_root, home) && !roots.contains(&assistant_root) {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootOrigin {
    Conventional,
    AlreadyTracked,
    Explicit,
    Bot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineRoot {
    pub provider: String,
    pub path: PathBuf,
    pub origin: RootOrigin,
    /// Support-matrix class (`GA`, `Supported`) or `operator` for a path
    /// that is not a conventional or bot store.
    pub class: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct MachineRootsOpts {
    /// Canonical provider ids. Empty means every [`ENROLLABLE_PROVIDERS`] id.
    /// `claude` and `opencode2` are stored as `claude-code` and `opencode`.
    /// `generic` and `generic_cli` are ignored and do not produce a root or an error.
    pub providers: Vec<String>,
    /// Desktop conventional roots only when false. When true, also the four
    /// bot stores [`provider_roots_in`] already adds.
    pub include_bots: bool,
    /// Operator opt-in paths. Not discovered and not canonicalized here.
    pub explicit_roots: Vec<PathBuf>,
    /// Dropped from [`MachineRoots::enroll`]. Nothing is deleted.
    pub exclude_roots: Vec<PathBuf>,
    /// Case-insensitive. Conventional and bot roots only.
    pub exclude_providers: Vec<String>,
    /// Case-insensitive substrings matched against the full path.
    pub exclude_path_substrings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedRoot {
    pub provider: String,
    pub class: &'static str,
    pub origin: RootOrigin,
    pub path: PathBuf,
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineRoots {
    /// Ingested, and installed into the timer set.
    pub enroll: Vec<MachineRoot>,
    pub skipped_missing: Vec<MachineRoot>,
    /// Not ingested and not part of the timer set.
    pub refused: Vec<RefusedRoot>,
}

/// Stat the fixed conventional table under `home`, union `known` paths that
/// still exist, and refuse excluded roots.
///
/// A conventional directory that canonicalizes to `$HOME` or `/` is
/// refused. A missing explicit path is [`MachineRoots::skipped_missing`].
pub fn machine_roots_in(home: &Path, known: &[PathBuf], opts: &MachineRootsOpts) -> MachineRoots {
    let mut enroll = Vec::new();
    let mut skipped_missing = Vec::new();
    let mut refused = Vec::new();
    // Every conventional path is claimed, including providers this call does
    // not enroll. Unselected paths are omitted from the result; claiming them
    // stops a known path at that location from being re-added as `tracked`.
    let mut claimed: Vec<PathBuf> = LEGACY_CONVENTIONAL
        .iter()
        .map(|rel| home.join(rel))
        .collect();

    for provider in ENROLLABLE_PROVIDERS {
        let class = support_class(provider);
        let selected = provider_selected(opts, provider);
        for rel in conventional_rels(provider) {
            let path = home.join(rel);
            claimed.push(path.clone());
            if !selected {
                continue;
            }
            if !path.is_dir() {
                skipped_missing.push(MachineRoot {
                    provider: (*provider).to_string(),
                    path,
                    origin: RootOrigin::Conventional,
                    class,
                });
                continue;
            }
            if !accept_walk_root(&path, home) {
                refused.push(RefusedRoot {
                    provider: (*provider).to_string(),
                    class,
                    origin: RootOrigin::Conventional,
                    path,
                    reason: "walk_root",
                });
                continue;
            }
            admit(
                &mut enroll,
                &mut refused,
                opts,
                provider,
                class,
                RootOrigin::Conventional,
                path,
            );
        }
    }

    if opts.include_bots {
        for root in bot_roots(home, opts) {
            if claimed.iter().any(|path| path == &root.path) {
                continue;
            }
            claimed.push(root.path.clone());
            admit(
                &mut enroll,
                &mut refused,
                opts,
                &root.provider,
                root.class,
                RootOrigin::Bot,
                root.path,
            );
        }
    }

    let mut tracked: Vec<PathBuf> = known
        .iter()
        .filter(|path| path.exists() && !claimed.iter().any(|claimed| claimed == *path))
        .cloned()
        .collect();
    tracked.sort();
    tracked.dedup();
    for path in tracked {
        admit(
            &mut enroll,
            &mut refused,
            opts,
            "tracked",
            "operator",
            RootOrigin::AlreadyTracked,
            path,
        );
    }

    let mut explicit = opts.explicit_roots.clone();
    explicit.sort();
    explicit.dedup();
    for path in explicit {
        if claimed.iter().any(|claimed| claimed == &path)
            || enroll.iter().any(|root| root.path == path)
            || refused.iter().any(|root| root.path == path)
        {
            continue;
        }
        if !path.exists() {
            skipped_missing.push(MachineRoot {
                provider: "explicit".to_string(),
                path,
                origin: RootOrigin::Explicit,
                class: "operator",
            });
            continue;
        }
        admit(
            &mut enroll,
            &mut refused,
            opts,
            "explicit",
            "operator",
            RootOrigin::Explicit,
            path,
        );
    }

    MachineRoots {
        enroll,
        skipped_missing,
        refused,
    }
}

/// For each origin, conventional stores that exist plus that provider's bot
/// extras, then `known` paths that exist. Duplicates are dropped. Origin
/// order is preserved.
pub fn refresh_roots(home: &Path, origins: &[&str], known: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for provider in origins {
        for path in provider_roots_in(home, provider) {
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    for path in known {
        if path.exists() && !roots.contains(path) {
            roots.push(path.clone());
        }
    }
    roots
}

fn provider_selected(opts: &MachineRootsOpts, provider: &str) -> bool {
    if opts.providers.is_empty() {
        return true;
    }
    opts.providers
        .iter()
        .any(|name| canonical_enroll_id(name) == Some(provider))
}

/// `None` when the id is ignored (`generic`, `generic_cli`) or not enrollable.
fn canonical_enroll_id(name: &str) -> Option<&'static str> {
    let lower = name.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "generic" | "generic_cli") {
        return None;
    }
    let aliased = provider_alias(&lower);
    ENROLLABLE_PROVIDERS
        .iter()
        .copied()
        .find(|id| *id == aliased)
}

fn provider_list_excluded(provider: &str, names: &[String]) -> bool {
    let provider = provider.to_ascii_lowercase();
    names
        .iter()
        .any(|name| name.to_ascii_lowercase() == provider)
}

fn excluded_path_needle<'a>(path: &Path, needles: &'a [String]) -> Option<&'a str> {
    let hay = path.to_string_lossy().to_ascii_lowercase();
    needles.iter().find_map(|needle| {
        let folded = needle.to_ascii_lowercase();
        if !folded.is_empty() && hay.contains(&folded) {
            Some(needle.as_str())
        } else {
            None
        }
    })
}

fn admit(
    enroll: &mut Vec<MachineRoot>,
    refused: &mut Vec<RefusedRoot>,
    opts: &MachineRootsOpts,
    provider: &str,
    class: &'static str,
    origin: RootOrigin,
    path: PathBuf,
) {
    if matches!(origin, RootOrigin::Conventional | RootOrigin::Bot)
        && provider_list_excluded(provider, &opts.exclude_providers)
    {
        refused.push(RefusedRoot {
            provider: provider.to_string(),
            class,
            origin,
            path,
            reason: "exclude_providers",
        });
        return;
    }
    if excluded_path_needle(&path, &opts.exclude_path_substrings).is_some() {
        refused.push(RefusedRoot {
            provider: provider.to_string(),
            class,
            origin,
            path,
            reason: "exclude_path_substrings",
        });
        return;
    }
    if opts.exclude_roots.iter().any(|excluded| excluded == &path) {
        return;
    }
    enroll.push(MachineRoot {
        provider: provider.to_string(),
        path,
        origin,
        class,
    });
}

fn bot_roots(home: &Path, opts: &MachineRootsOpts) -> Vec<MachineRoot> {
    let assistants = assistant_roots(home);
    let mut roots = Vec::new();
    for provider in ["opencode", "dsh", "openclaw", "pi-durable"] {
        if !provider_selected(opts, provider) {
            continue;
        }
        let class = support_class(provider);
        for path in bot_extra_dirs(home, &assistants, provider) {
            if roots.iter().any(|root: &MachineRoot| root.path == path) {
                continue;
            }
            roots.push(MachineRoot {
                provider: provider.to_string(),
                path,
                origin: RootOrigin::Bot,
                class,
            });
        }
    }
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    roots
}

fn default_record_roots() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestConfig {
    pub roots: Vec<PathBuf>,
    pub providers: Option<Vec<String>>,
    pub batch_size: usize,
    pub inline_threshold: usize,
    pub fail_fast: bool,
    /// Longest JSONL line read into memory. A longer line is quarantined as a
    /// hash stub and the cursor moves past it. Zero, the default, uses each
    /// adapter's declared `max_record_bytes` (16 MiB, or 32 MiB for Codex).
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
    /// When false, discovered files are still ingested, but `cfg.roots` are not
    /// merged into `installations.roots_json` and the installation fingerprint
    /// is left alone. Enrolled passes set this. Every other caller leaves it true.
    #[serde(default = "default_record_roots")]
    pub record_roots: bool,
    /// Session directories that are dsh even though the path has no `.dsh`
    /// segment. Empty unless this pass was named as dsh. A `/sessions` suffix
    /// is not membership: grok, prime, and pi-durable use that suffix too.
    #[serde(default)]
    pub dsh_roots: Vec<PathBuf>,
    /// Ingest `.jsonl` and SQLite files no provider claims with the generic
    /// `reference` adapters. Off by default: such files are skipped and
    /// counted as unrecognized.
    #[serde(default)]
    pub include_unrecognized: bool,
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            roots: vec![],
            providers: None,
            batch_size: 64,
            inline_threshold: 64 * 1024,
            fail_fast: false,
            max_record_bytes: 0,
            force_rescan: false,
            exclude_providers: vec![],
            exclude_path_substrings: vec![],
            record_roots: default_record_roots(),
            dsh_roots: vec![],
            include_unrecognized: false,
        }
    }
}

/// Name the dsh session trees for this pass.
///
/// A tree under `/.dsh/` or `/providers/dsh/` is recognized from the path.
/// A bot `[dsh] home` is `<home>/sessions`, so enroll passes that root's
/// provider and a pass filtered to `dsh` names every root. A `/sessions`
/// suffix alone is not a dsh tree.
pub fn bind_dsh_roots(cfg: &mut IngestConfig, provider: Option<&str>) {
    if !cfg.dsh_roots.is_empty() {
        return;
    }
    let named = provider.is_some_and(|id| id.eq_ignore_ascii_case("dsh"));
    let filtered = cfg
        .providers
        .as_ref()
        .is_some_and(|ids| ids.len() == 1 && ids[0].eq_ignore_ascii_case("dsh"));
    if named || filtered {
        cfg.dsh_roots = cfg.roots.clone();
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
        excluded_path_needle(path, &self.exclude_path_substrings)
            .map(|needle| format!("path matches exclude_path_substrings: {needle}"))
    }

    pub fn provider_excluded(&self, provider: &str) -> bool {
        provider_list_excluded(provider, &self.exclude_providers)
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
        std::fs::create_dir_all(home.path().join(".pi/agent/sessions")).unwrap();
        std::fs::create_dir_all(home.path().join(".local/share/opencode")).unwrap();
        assert_eq!(
            provider_roots_in(home.path(), "pi"),
            vec![home.path().join(".pi/agent/sessions")]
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

    #[test]
    fn machine_roots_unions_conventional_and_known_and_drops_missing() {
        let mut ids: Vec<&str> = CONVENTIONAL.iter().map(|row| row.0).collect();
        ids.dedup();
        assert_eq!(ids, ENROLLABLE_PROVIDERS);

        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        let claude = home.path().join(".claude/projects");
        std::fs::create_dir_all(&pi).unwrap();
        std::fs::create_dir_all(&claude).unwrap();
        let tracked = home.path().join("work/notes");
        std::fs::create_dir_all(&tracked).unwrap();
        let missing_known = home.path().join("gone");
        let missing_explicit = home.path().join("also-gone");
        // A whole-home root an earlier release tracked is not re-added.
        let legacy = home.path().join(".claude");

        let opts = MachineRootsOpts {
            explicit_roots: vec![missing_explicit.clone()],
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(
            home.path(),
            &[tracked.clone(), missing_known.clone(), legacy.clone()],
            &opts,
        );
        assert!(paths_of(&got).iter().all(|path| path != &legacy));

        assert_eq!(
            got.enroll
                .iter()
                .map(|root| root.path.clone())
                .collect::<Vec<_>>(),
            vec![pi.clone(), claude.clone(), tracked.clone()]
        );
        assert_eq!(got.enroll[0].provider, "pi");
        assert_eq!(got.enroll[0].class, "GA");
        assert_eq!(got.enroll[0].origin, RootOrigin::Conventional);
        assert_eq!(got.enroll[1].provider, "claude-code");
        assert_eq!(got.enroll[1].class, "GA");
        assert_eq!(got.enroll[2].provider, "tracked");
        assert_eq!(got.enroll[2].class, "operator");
        assert_eq!(got.enroll[2].origin, RootOrigin::AlreadyTracked);
        assert!(!got.enroll.iter().any(|root| root.path == missing_known));
        assert!(!got
            .skipped_missing
            .iter()
            .any(|root| root.path == missing_known));

        let skipped: Vec<_> = got
            .skipped_missing
            .iter()
            .map(|root| {
                (
                    root.provider.as_str(),
                    root.path.strip_prefix(home.path()).unwrap().to_path_buf(),
                    root.origin,
                )
            })
            .collect();
        assert_eq!(
            skipped,
            vec![
                (
                    "codex",
                    PathBuf::from(".codex/sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "codex",
                    PathBuf::from(".codex/archived_sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "grok",
                    PathBuf::from(".grok/sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "opencode",
                    PathBuf::from(".local/share/opencode"),
                    RootOrigin::Conventional
                ),
                ("hermes", PathBuf::from(".hermes"), RootOrigin::Conventional),
                (
                    "openclaw",
                    PathBuf::from(".openclaw"),
                    RootOrigin::Conventional
                ),
                (
                    "goose",
                    PathBuf::from(".local/share/goose/sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "prime",
                    PathBuf::from(".prime/agent/sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "prime",
                    PathBuf::from(".prime/agent/sessions-archive"),
                    RootOrigin::Conventional
                ),
                (
                    "pi-durable",
                    PathBuf::from(".harness-relay/pi-durable/sessions"),
                    RootOrigin::Conventional
                ),
                (
                    "dsh",
                    PathBuf::from(".dsh/sessions"),
                    RootOrigin::Conventional
                ),
                ("explicit", PathBuf::from("also-gone"), RootOrigin::Explicit),
            ]
        );
        assert!(got.refused.is_empty());

        let sessions = home.path().join(".prime/agent/sessions");
        let archive = home.path().join(".prime/agent/sessions-archive");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        let got = machine_roots_in(home.path(), &[], &MachineRootsOpts::default());
        let sessions_at = got
            .enroll
            .iter()
            .position(|root| root.path == sessions)
            .unwrap();
        let archive_at = got
            .enroll
            .iter()
            .position(|root| root.path == archive)
            .unwrap();
        assert_eq!(archive_at, sessions_at + 1);
        assert_eq!(got.enroll[sessions_at].provider, "prime");
        assert_eq!(got.enroll[archive_at].provider, "prime");
    }

    #[test]
    fn machine_roots_does_not_treat_arbitrary_sessions_dir_as_dsh() {
        let home = tempfile::tempdir().unwrap();
        let dsh_file = home.path().join(".dsh/sessions/proj/sess/session.jsonl");
        std::fs::create_dir_all(dsh_file.parent().unwrap()).unwrap();
        std::fs::write(&dsh_file, "{}\n").unwrap();
        let notes = home.path().join("notes/sessions");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("session.jsonl"), "{}\n").unwrap();

        let opts = MachineRootsOpts::default();
        let got = machine_roots_in(home.path(), &[], &opts);
        let dsh_root = home.path().join(".dsh/sessions");
        assert_eq!(
            got.enroll
                .iter()
                .find(|root| root.path == dsh_root)
                .map(|root| (root.provider.as_str(), root.class, root.origin)),
            Some(("dsh", "Supported", RootOrigin::Conventional))
        );
        assert!(paths_of(&got).iter().all(|path| path != &notes));
        assert!(!paths_of(&got)
            .iter()
            .any(|path| path.ends_with("session.jsonl")));

        let known = [notes];
        let got = machine_roots_in(home.path(), &known, &opts);
        let labeled = got
            .enroll
            .iter()
            .find(|root| root.path == known[0])
            .unwrap();
        assert_eq!(labeled.provider, "tracked");
        assert_eq!(labeled.class, "operator");
        assert_eq!(labeled.origin, RootOrigin::AlreadyTracked);
        assert_ne!(labeled.provider, "dsh");
        assert_ne!(labeled.class, "GA");
    }

    #[test]
    fn machine_roots_skips_bots_retired_and_generic() {
        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        std::fs::create_dir_all(&pi).unwrap();
        let retired_root = home.path().join("retired-agent");
        let retired_paths = [
            retired_root.join(".local/share/opencode"),
            home.path().join("retired-dsh/sessions"),
            retired_root.join(".openclaw"),
            home.path().join("retired-state"),
            retired_root.join(".harness-relay/pi-durable/sessions"),
        ];
        for path in &retired_paths {
            std::fs::create_dir_all(path).unwrap();
        }
        let retired = home.path().join(".harness-relay/bots.retired");
        std::fs::create_dir_all(&retired).unwrap();
        std::fs::write(
            retired.join("old.toml"),
            format!(
                "assistant_root = \"{}\"\n\n[dsh]\nhome = \"{}\"\n\n[openclaw]\nstate_dir = \"{}\"\n",
                retired_root.display(),
                home.path().join("retired-dsh").display(),
                home.path().join("retired-state").display()
            ),
        )
        .unwrap();

        let opts = MachineRootsOpts {
            providers: vec!["generic".into(), "generic_cli".into(), "pi".into()],
            include_bots: true,
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &[], &opts);
        assert_eq!(got.enroll.len(), 1, "{:?}", got.enroll);
        assert_eq!(got.enroll[0].path, pi);
        assert_eq!(got.enroll[0].provider, "pi");
        assert!(got.skipped_missing.is_empty());
        assert!(got.refused.is_empty());
        for path in &retired_paths {
            assert!(
                paths_of(&got).iter().all(|got_path| got_path != path),
                "retired path returned: {}",
                path.display()
            );
        }
        assert!(paths_of(&got)
            .iter()
            .all(|path| !path.components().any(|c| c.as_os_str() == "bots.retired")));

        let only_generic = MachineRootsOpts {
            providers: vec!["generic".into(), "GENERIC_CLI".into()],
            include_bots: true,
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &[], &only_generic);
        assert!(got.enroll.is_empty());
        assert!(got.skipped_missing.is_empty());
        assert!(got.refused.is_empty());

        std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
        std::fs::create_dir_all(home.path().join(".local/share/opencode")).unwrap();
        let aliased = MachineRootsOpts {
            providers: vec!["claude".into(), "opencode2".into()],
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &[], &aliased);
        assert_eq!(
            got.enroll
                .iter()
                .map(|root| root.provider.as_str())
                .collect::<Vec<_>>(),
            vec!["claude-code", "opencode"]
        );
    }

    #[test]
    fn refresh_roots_for_pi_does_not_include_claude_home() {
        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        let claude = home.path().join(".claude/projects");
        std::fs::create_dir_all(&pi).unwrap();
        std::fs::create_dir_all(&claude).unwrap();
        assert_eq!(refresh_roots(home.path(), &["pi"], &[]), vec![pi]);
    }

    #[test]
    fn refresh_roots_still_includes_an_explicitly_tracked_root() {
        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        let claude = home.path().join(".claude");
        std::fs::create_dir_all(&pi).unwrap();
        std::fs::create_dir_all(&claude).unwrap();
        let missing = home.path().join("missing-tracked");
        assert_eq!(
            refresh_roots(home.path(), &["pi"], &[claude.clone(), missing]),
            vec![pi, claude]
        );
    }

    #[test]
    fn include_bots_adds_existing_bot_stores_only() {
        let home = tempfile::tempdir().unwrap();
        let bot = home.path().join("agents/bot");
        let opencode = bot.join(".local/share/opencode");
        let openclaw = bot.join(".openclaw");
        let pi_durable = bot.join(".harness-relay/pi-durable/sessions");
        let claude = bot.join(".claude/projects");
        let codex = bot.join(".codex");
        let pi_tree = bot.join(".pi/agent/sessions");
        let dsh_home = home.path().join("var/dsh-home");
        let dsh = dsh_home.join("sessions");
        let state_dir = home.path().join("var/openclaw-state");
        for path in [
            &opencode,
            &openclaw,
            &pi_durable,
            &claude,
            &codex,
            &pi_tree,
            &dsh,
            &state_dir,
        ] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::write(claude.join("session.jsonl"), "{}\n").unwrap();
        std::fs::write(codex.join("rollout-1.jsonl"), "{}\n").unwrap();
        std::fs::write(pi_tree.join("session.jsonl"), "{}\n").unwrap();

        let retired_root = home.path().join("agents/retired");
        let retired_store = retired_root.join(".local/share/opencode");
        std::fs::create_dir_all(&retired_store).unwrap();
        let bots = home.path().join(".harness-relay/bots");
        std::fs::create_dir_all(&bots).unwrap();
        std::fs::write(
            bots.join("bot.toml"),
            format!(
                "assistant_root = \"{}\"\n\n[dsh]\nhome = \"{}\"\n\n[openclaw]\nstate_dir = \"{}\"\n",
                bot.display(),
                dsh_home.display(),
                state_dir.display()
            ),
        )
        .unwrap();
        let retired = home.path().join(".harness-relay/bots.retired");
        std::fs::create_dir_all(&retired).unwrap();
        std::fs::write(
            retired.join("old.toml"),
            format!("assistant_root = \"{}\"\n", retired_root.display()),
        )
        .unwrap();

        let off = machine_roots_in(home.path(), &[], &MachineRootsOpts::default());
        assert!(off.enroll.is_empty(), "{:?}", off.enroll);

        let opts = MachineRootsOpts {
            include_bots: true,
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &[], &opts);
        let mut expected = vec![
            MachineRoot {
                provider: "opencode".into(),
                path: opencode,
                origin: RootOrigin::Bot,
                class: "GA",
            },
            MachineRoot {
                provider: "dsh".into(),
                path: dsh,
                origin: RootOrigin::Bot,
                class: "Supported",
            },
            MachineRoot {
                provider: "openclaw".into(),
                path: openclaw,
                origin: RootOrigin::Bot,
                class: "Supported",
            },
            MachineRoot {
                provider: "openclaw".into(),
                path: state_dir,
                origin: RootOrigin::Bot,
                class: "Supported",
            },
            MachineRoot {
                provider: "pi-durable".into(),
                path: pi_durable,
                origin: RootOrigin::Bot,
                class: "Supported",
            },
        ];
        expected.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(got.enroll, expected);
        assert!(got.refused.is_empty());
        for banned in [
            bot.join(".claude"),
            bot.join(".codex"),
            bot.join(".pi"),
            retired_store,
        ] {
            assert!(
                paths_of(&got).iter().all(|path| !path.starts_with(&banned)),
                "unexpected {}",
                banned.display()
            );
        }
    }

    #[test]
    fn machine_roots_labels_nonconventional_known_as_operator() {
        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        std::fs::create_dir_all(&pi).unwrap();
        let notes = home.path().join("notes/sessions");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("session.jsonl"), "{}\n").unwrap();
        let explicit = home.path().join("work/explicit-root");
        std::fs::create_dir_all(&explicit).unwrap();
        let opts = MachineRootsOpts {
            explicit_roots: vec![explicit.clone(), home.path().to_path_buf()],
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &[pi.clone(), notes.clone()], &opts);

        let pi_root = got.enroll.iter().find(|root| root.path == pi).unwrap();
        assert_eq!(pi_root.provider, "pi");
        assert_eq!(pi_root.class, "GA");
        assert_eq!(pi_root.origin, RootOrigin::Conventional);
        assert_eq!(got.enroll.iter().filter(|root| root.path == pi).count(), 1);

        let notes_root = got.enroll.iter().find(|root| root.path == notes).unwrap();
        assert_eq!(notes_root.provider, "tracked");
        assert_eq!(notes_root.class, "operator");
        assert_eq!(notes_root.origin, RootOrigin::AlreadyTracked);
        assert_ne!(notes_root.provider, "dsh");
        assert_ne!(notes_root.class, "GA");

        let explicit_root = got
            .enroll
            .iter()
            .find(|root| root.path == explicit)
            .unwrap();
        assert_eq!(explicit_root.provider, "explicit");
        assert_eq!(explicit_root.class, "operator");
        assert_eq!(explicit_root.origin, RootOrigin::Explicit);

        let home_root = got
            .enroll
            .iter()
            .find(|root| root.path == home.path())
            .unwrap();
        assert_eq!(home_root.provider, "explicit");
        assert_eq!(home_root.class, "operator");
        assert_eq!(home_root.origin, RootOrigin::Explicit);
        assert!(got.refused.iter().all(|root| root.path != home.path()));
    }

    #[test]
    fn machine_roots_refuses_excluded_provider_and_substring_before_walk() {
        let home = tempfile::tempdir().unwrap();
        let pi = home.path().join(".pi/agent/sessions");
        let hermes = home.path().join(".hermes");
        let codex = home.path().join(".codex/sessions");
        std::fs::create_dir_all(&pi).unwrap();
        std::fs::create_dir_all(&hermes).unwrap();
        std::fs::create_dir_all(&codex).unwrap();
        let pi_file = pi.join("session.jsonl");
        let hermes_file = hermes.join("state.db");
        std::fs::write(&pi_file, "{}\n").unwrap();
        std::fs::write(&hermes_file, b"not-sqlite").unwrap();
        let tracked = home.path().join("var/secret-scratch/notes");
        let explicit = home.path().join("var/secret-scratch/explicit");
        std::fs::create_dir_all(&tracked).unwrap();
        std::fs::create_dir_all(&explicit).unwrap();
        std::fs::write(tracked.join("session.jsonl"), "{}\n").unwrap();

        let opts = MachineRootsOpts {
            explicit_roots: vec![explicit.clone()],
            exclude_providers: vec!["Hermes".into(), "goose".into()],
            exclude_path_substrings: vec!["Secret-Scratch".into(), ".codex".into()],
            ..MachineRootsOpts::default()
        };
        let known = [tracked];
        let got = machine_roots_in(home.path(), &known, &opts);

        assert!(got
            .enroll
            .iter()
            .any(|root| root.path == pi && root.provider == "pi"));
        assert!(!paths_of(&got)
            .iter()
            .any(|path| { path.ends_with("session.jsonl") || path.ends_with("state.db") }));
        assert!(got
            .skipped_missing
            .iter()
            .any(|root| { root.provider == "goose" && root.origin == RootOrigin::Conventional }));
        assert!(!got.refused.iter().any(|root| root.provider == "goose"));
        assert!(!got
            .skipped_missing
            .iter()
            .any(|root| root.path == hermes || root.path == codex));

        let hermes_root = got.refused.iter().find(|root| root.path == hermes).unwrap();
        assert_eq!(hermes_root.reason, "exclude_providers");
        assert_eq!(hermes_root.provider, "hermes");
        assert_eq!(hermes_root.class, "Supported");
        assert_eq!(hermes_root.origin, RootOrigin::Conventional);

        let codex_root = got.refused.iter().find(|root| root.path == codex).unwrap();
        assert_eq!(codex_root.reason, "exclude_path_substrings");
        assert_eq!(codex_root.provider, "codex");
        assert_eq!(codex_root.class, "Supported");
        assert_eq!(codex_root.origin, RootOrigin::Conventional);

        let tracked_root = got
            .refused
            .iter()
            .find(|root| root.path == known[0])
            .unwrap();
        assert_eq!(tracked_root.reason, "exclude_path_substrings");
        assert_eq!(tracked_root.provider, "tracked");
        assert_eq!(tracked_root.class, "operator");
        assert_eq!(tracked_root.origin, RootOrigin::AlreadyTracked);

        let explicit_root = got
            .refused
            .iter()
            .find(|root| root.path == explicit)
            .unwrap();
        assert_eq!(explicit_root.reason, "exclude_path_substrings");
        assert_eq!(explicit_root.provider, "explicit");
        assert_eq!(explicit_root.class, "operator");
        assert_eq!(explicit_root.origin, RootOrigin::Explicit);

        let dropped = MachineRootsOpts {
            explicit_roots: vec![explicit.clone()],
            exclude_roots: vec![pi.clone()],
            ..MachineRootsOpts::default()
        };
        let got = machine_roots_in(home.path(), &known, &dropped);
        assert!(!got.enroll.iter().any(|root| root.path == pi));
        assert!(!got.refused.iter().any(|root| root.path == pi));
        assert!(got.enroll.iter().any(|root| root.path == explicit));
    }

    #[test]
    fn record_roots_defaults_true_when_json_omits_the_field() {
        assert!(IngestConfig::default().record_roots);
        let mut value = serde_json::to_value(IngestConfig::default()).expect("config json");
        let obj = value.as_object_mut().expect("config object");
        assert!(obj.remove("record_roots").is_some());
        assert!(obj.remove("dsh_roots").is_some());
        let cfg: IngestConfig = serde_json::from_value(value).expect("deserialize omitted field");
        assert!(cfg.record_roots);
        assert!(cfg.dsh_roots.is_empty());
    }

    #[test]
    fn hermes_home_is_a_refresh_root_and_home_itself_is_not() {
        let home = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        HERMES_HOME_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(extra.path().to_path_buf()));
        let roots = provider_roots_in(home.path(), "hermes");
        HERMES_HOME_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(home.path().to_path_buf()));
        let refused = provider_roots_in(home.path(), "hermes");
        HERMES_HOME_OVERRIDE.with(|slot| *slot.borrow_mut() = None);
        assert_eq!(roots, vec![extra.path().to_path_buf()]);
        assert!(refused.is_empty(), "{refused:?}");
    }

    #[test]
    fn bots_dir_env_and_tilde_assistant_root() {
        let home = tempfile::tempdir().unwrap();
        let bots = tempfile::tempdir().unwrap();
        let assistant = home.path().join("work/bot");
        let store = assistant.join(".local/share/opencode");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(
            bots.path().join("bot.toml"),
            "assistant_root = \"~/work/bot\"\n",
        )
        .unwrap();
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(bots.path().to_path_buf()));
        let roots = provider_roots_in(home.path(), "opencode");
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = None);
        assert!(roots.contains(&store), "{roots:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_conventional_symlink_to_home_is_refused() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".claude")).unwrap();
        let link = home.path().join(".claude/projects");
        std::os::unix::fs::symlink(home.path(), &link).unwrap();
        let got = machine_roots_in(home.path(), &[], &MachineRootsOpts::default());
        assert!(got.enroll.iter().all(|root| root.path != link));
        assert!(
            got.refused
                .iter()
                .any(|root| root.path == link && root.reason == "walk_root"),
            "{:?}",
            got.refused
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_bot_store_symlink_to_home_is_not_walked() {
        let home = tempfile::tempdir().unwrap();
        let bots = tempfile::tempdir().unwrap();
        let assistant = home.path().join("work/bot");
        std::fs::create_dir_all(&assistant).unwrap();
        std::os::unix::fs::symlink(home.path(), assistant.join(".openclaw")).unwrap();
        std::fs::write(
            bots.path().join("bot.toml"),
            "assistant_root = \"~/work/bot\"\n",
        )
        .unwrap();
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(bots.path().to_path_buf()));
        let roots = provider_roots_in(home.path(), "openclaw");
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = None);
        assert!(
            roots
                .iter()
                .all(|path| path != &assistant.join(".openclaw")),
            "{roots:?}"
        );
    }

    #[test]
    fn dsh_home_of_slash_is_not_a_session_walk() {
        let home = tempfile::tempdir().unwrap();
        let bots = home.path().join(".harness-relay/bots");
        std::fs::create_dir_all(&bots).unwrap();
        std::fs::write(bots.join("dsh.toml"), "[dsh]\nhome = \"/\"\n").unwrap();
        let roots = provider_roots_in(home.path(), "dsh");
        assert!(
            roots.iter().all(|path| path != Path::new("/sessions")),
            "{roots:?}"
        );
    }

    #[test]
    fn conventional_roots_include_their_own_provider() {
        let home = tempfile::tempdir().unwrap();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/providers");
        let copies = [
            ("grok/events.jsonl", ".grok/sessions/cwd/sess/events.jsonl"),
            (
                "prime/sess-prime-1.jsonl",
                ".prime/agent/sessions/sess-prime-1.jsonl",
            ),
            (
                "prime/sess-prime-1.jsonl",
                ".prime/agent/sessions-archive/old.jsonl",
            ),
            (
                "pi/session.jsonl",
                ".pi/agent/sessions/--tmp--/session.jsonl",
            ),
            (
                "claude-code/session.jsonl",
                ".claude/projects/-tmp-claude-tools/session.jsonl",
            ),
            (
                "codex/rollout.jsonl",
                ".codex/sessions/2026/07/01/rollout.jsonl",
            ),
            ("opencode/opencode.db", ".local/share/opencode/opencode.db"),
            ("hermes/state.db", ".hermes/state.db"),
            (
                "goose/sessions.db",
                ".local/share/goose/sessions/sessions.db",
            ),
            (
                "pi-durable/hr-fixture.sqlite",
                ".harness-relay/pi-durable/sessions/hr-fixture.sqlite",
            ),
            (
                "dsh/sess-dsh-1/session.v3.jsonl",
                ".dsh/sessions/proj/sess/session.v3.jsonl",
            ),
            (
                "openclaw/sessions/sess.jsonl",
                ".openclaw/sessions/sess.jsonl",
            ),
        ];
        for (src, dest) in copies {
            let dest = home.path().join(dest);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::copy(fixtures.join(src), dest).unwrap();
        }
        let bot_home = home.path().join("var/dsh-home");
        let bot_log = bot_home.join("sessions/proj/s/session.v3.jsonl");
        std::fs::create_dir_all(bot_log.parent().unwrap()).unwrap();
        std::fs::copy(fixtures.join("dsh/sess-dsh-1/session.v3.jsonl"), &bot_log).unwrap();
        let bots = tempfile::tempdir().unwrap();
        std::fs::write(
            bots.path().join("dsh.toml"),
            format!("[dsh]\nhome = \"{}\"\n", bot_home.display()),
        )
        .unwrap();
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(bots.path().to_path_buf()));
        let got = machine_roots_in(
            home.path(),
            &[],
            &MachineRootsOpts {
                include_bots: true,
                ..MachineRootsOpts::default()
            },
        );
        BOTS_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = None);

        let bot_sessions = bot_home.join("sessions");
        assert!(
            got.enroll
                .iter()
                .any(|root| root.provider == "dsh" && root.path == bot_sessions),
            "{:?}",
            got.enroll
        );
        for provider in ENROLLABLE_PROVIDERS {
            assert!(
                got.enroll.iter().any(|root| root.provider == *provider),
                "missing {provider}: {:?}",
                got.enroll
            );
        }

        let vault_dir = tempfile::tempdir().unwrap();
        let mut vault = tv_store::Vault::init(vault_dir.path()).unwrap();
        for root in &got.enroll {
            let mut cfg = IngestConfig {
                roots: vec![root.path.clone()],
                ..IngestConfig::default()
            };
            bind_dsh_roots(&mut cfg, Some(root.provider.as_str()));
            let report = crate::discover::discover_sources(&cfg);
            let included: Vec<_> = report
                .results
                .iter()
                .filter(|result| result.decision == tv_domain::source::DiscoveryDecision::Included)
                .filter_map(|result| result.source.as_ref())
                .collect();
            assert!(
                included
                    .iter()
                    .any(|source| source.provider == root.provider),
                "provider {} root {} {:?}",
                root.provider,
                root.path.display(),
                report.results
            );
            if root.provider != "dsh" {
                assert!(
                    report
                        .results
                        .iter()
                        .all(|result| !result.reason.contains("not a dsh session generation")),
                    "{} {:?}",
                    root.provider,
                    report.results
                );
            }
            let out = crate::pipeline::ingest(&mut vault, &cfg).unwrap();
            assert!(out.errors.is_empty(), "{} {:?}", root.provider, out.errors);
            assert!(
                out.stats.inserted > 0,
                "{} inserted {}",
                root.provider,
                out.stats.inserted
            );
            assert!(!out.sources_all_skipped(), "{}", root.provider);
        }
    }

    fn paths_of(got: &MachineRoots) -> Vec<PathBuf> {
        got.enroll
            .iter()
            .map(|root| root.path.clone())
            .chain(got.skipped_missing.iter().map(|root| root.path.clone()))
            .chain(got.refused.iter().map(|root| root.path.clone()))
            .collect()
    }
}
