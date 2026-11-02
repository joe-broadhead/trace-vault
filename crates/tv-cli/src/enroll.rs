//! Opt-in machine enrollment. Policy is `$VAULT/enrollment.json`.
//!
//! `--commit` writes that file with `bootstrap: in_progress` before the pass
//! and installs a user launchd or systemd unit unless `--no-supervisor` is set
//! or the host is Windows. `bootstrap` becomes `complete` only after a pass
//! over every enrolled root exits 0, from `enroll --commit` or from a resumed
//! `sync --enrolled`. A killed pass leaves the file so `sync --enrolled` can
//! resume. Enrolled passes do not record roots, and each root is read only
//! by its own provider's adapter. The unit sets no log paths: the job's
//! output is discarded (launchd) or kept by the user journal (systemd), and
//! `supervisor.log` is the record. Unenroll removes the policy, a recorded
//! unit, and `supervisor.log{,.1}`. It does not remove vault evidence.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tv_ingest::{
    bind_dsh_roots, ingest, machine_roots_in, walk_root_refusal, IngestConfig, MachineRoot,
    MachineRoots, MachineRootsOpts, RefusedRoot, RootOrigin, ENROLLABLE_PROVIDERS,
};
use tv_store::vault::{StoreError, DEFAULT_LOCK_TIMEOUT};
use tv_store::Vault;

const JSONL_PROVIDERS: &[&str] = &["pi", "claude-code", "codex", "grok", "prime", "dsh"];
const SQLITE_PROVIDERS: &[&str] = &["opencode", "hermes", "openclaw", "goose", "pi-durable"];

pub(crate) enum EnrollMode {
    Preview,
    /// `no_supervisor` skips the unit. The policy file is still written.
    Commit {
        no_supervisor: bool,
    },
}

pub(crate) struct EnrollArgs {
    pub mode: EnrollMode,
    pub include_bots: bool,
    pub providers: Vec<String>,
    pub roots: Vec<PathBuf>,
    pub exclude_roots: Vec<PathBuf>,
    pub interval_secs: u64,
    pub batch_size: usize,
    /// Repeatable `provider=seconds`. Empty keeps one global interval.
    pub provider_intervals: Vec<String>,
    /// How long a pass waits for `vault.lock`.
    pub lock_timeout: Duration,
}

impl Default for EnrollArgs {
    fn default() -> Self {
        Self {
            mode: EnrollMode::Preview,
            include_bots: false,
            providers: Vec::new(),
            roots: Vec::new(),
            exclude_roots: Vec::new(),
            interval_secs: 60,
            batch_size: 64,
            provider_intervals: Vec::new(),
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        }
    }
}

pub(crate) struct SyncArgs {
    pub only_roots: Vec<PathBuf>,
    pub batch_size: usize,
    /// How long a pass waits for `vault.lock`.
    pub lock_timeout: Duration,
}

struct Prepared {
    providers: Vec<String>,
    explicit: Vec<PathBuf>,
    exclude: Vec<PathBuf>,
    provider_intervals: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct EnrollmentFile {
    version: u32,
    scope: String,
    include_bots: bool,
    interval_secs: u64,
    providers: Vec<String>,
    explicit_roots: Vec<PathBuf>,
    exclude_roots: Vec<PathBuf>,
    /// Null means no unit is installed. The key is required.
    supervisor: Supervisor,
    /// Missing on files written before this field means the pass finished.
    #[serde(default = "bootstrap_complete")]
    bootstrap: Bootstrap,
    /// Empty keeps `interval_secs` for every provider. The unit still fires
    /// at that global interval. A listed provider is skipped until its own
    /// seconds have elapsed since the last attempt.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    provider_intervals: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at: Option<String>,
}

/// `in_progress` is written before the first pass. `complete` is written only
/// after a pass exits 0. A file that omits the field is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Bootstrap {
    InProgress,
    Complete,
}

fn bootstrap_complete() -> Bootstrap {
    Bootstrap::Complete
}

/// JSON null means no unit. Not `Option` and not `#[serde(default)]`: an
/// absent key must stay an error. See `Deserialize` — forwarding to
/// `Option::deserialize` would accept that absent key.
#[derive(Debug, Clone, PartialEq)]
struct Supervisor(Option<SupervisorUnit>);

impl Serialize for Supervisor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(unit) => unit.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for Supervisor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // `missing_field` calls this impl. `Option::deserialize` hits
        // `deserialize_option` and becomes None. `Value` hits `deserialize_any`
        // and stays a hard error. JSON null is still no unit.
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.is_null() {
            return Ok(Self(None));
        }
        match serde_json::from_value::<SupervisorUnit>(value) {
            Ok(unit) => Ok(Self(Some(unit))),
            Err(err) => Err(serde::de::Error::custom(err)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SupervisorUnit {
    kind: SupervisorKind,
    label: String,
    unit_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SupervisorKind {
    Launchd,
    Systemd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupervisorHost {
    Launchd,
    Systemd,
    Windows,
}

struct OpenedPolicy {
    known: Vec<PathBuf>,
    exclude_providers: Vec<String>,
    exclude_path_substrings: Vec<String>,
    last_run_id: Option<String>,
    last_run_state: Option<String>,
}

enum PolicyRead {
    Absent,
    Locked,
    Ready(OpenedPolicy),
}

enum PassStop {
    Completed {
        any_error: bool,
    },
    LockBusy {
        any_error: bool,
    },
    /// Derived rebuild failed. Bootstrap stays `in_progress`.
    RebuildFailed {
        any_error: bool,
    },
}

struct PreviewView<'a> {
    vault: &'a Path,
    include_bots: bool,
    interval_secs: u64,
    provider_intervals: &'a BTreeMap<String, u64>,
    label: String,
    label_provisional: bool,
    vault_will_be_created: bool,
    roots: &'a MachineRoots,
}

struct OneRoot {
    inserted: u64,
    previously_seen: u64,
    failed: bool,
    included: u64,
    skipped: u64,
    rejected: u64,
    error_class: String,
}

enum OpenForIngest {
    Ready(Vault),
    Locked,
    Failed(anyhow::Error),
}

pub(crate) fn current_home() -> Result<PathBuf> {
    tv_domain::source::home_dir().context("HOME is not set")
}

/// An interactive command found a vault that needs its one-time schema
/// upgrade while another process holds the writer lock.
const BUSY_UPGRADE_HINT: &str = "error: the vault needs a one-time schema upgrade and another \
     trace-vault process (sync, watch, or an enrolled job) is writing; retry, or raise --lock-timeout";

pub(crate) fn command_enroll(
    home: &Path,
    vault_dir: &Path,
    args: &EnrollArgs,
    json: bool,
    ndjson: bool,
) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    let prepared = preflight(args, &home)?;
    let policy = match read_policy(vault_dir, false, args.lock_timeout)? {
        PolicyRead::Locked => {
            eprintln!("{BUSY_UPGRADE_HINT}");
            return Ok(crate::exit::BUSY);
        }
        other => other,
    };
    let roots = resolve_roots(&home, &prepared, args.include_bots, &policy);
    if matches!(args.mode, EnrollMode::Preview) {
        emit_preview(
            vault_dir,
            args,
            &roots,
            !vault_dir.join("vault.sqlite3").is_file(),
            json,
            ndjson,
        )?;
        return Ok(0);
    }
    eprint_paths(&ordered_enroll(&roots.enroll));
    if !roots.refused.is_empty() {
        eprintln!("refused:");
        for root in &roots.refused {
            eprintln!(
                "  {:<13} {:<10} {:<16} {}  {}",
                root.provider,
                root.class,
                origin_label(root.origin),
                root.path.display(),
                root.reason
            );
        }
    }
    // The policy exists before the pass. A kill during ingest leaves a file
    // `sync --enrolled` can resume, and does not wipe cursors on the next
    // commit of the same roots. Lock-busy already returned above.
    ensure_vault_dir(vault_dir)?;
    let no_supervisor = match args.mode {
        EnrollMode::Commit { no_supervisor } => no_supervisor,
        EnrollMode::Preview => false,
    };
    let host = host_supervisor();
    let mut file = new_enrollment(&prepared, args);
    write_enrollment_file(vault_dir, &file)?;
    let mut unit_failed = false;
    if !no_supervisor && host != SupervisorHost::Windows {
        match install_supervisor(&home, vault_dir, &file, host) {
            Ok(unit) => {
                file.supervisor = Supervisor(Some(unit.clone()));
                if let Err(err) = write_enrollment_file(vault_dir, &file) {
                    let _ = release_unit(&unit, false);
                    file.supervisor = Supervisor(None);
                    let _ = write_enrollment_file(vault_dir, &file);
                    eprintln!("supervisor install failed: {err:#}");
                    unit_failed = true;
                }
            }
            Err(err) => {
                eprintln!("supervisor install failed: {err:#}");
                unit_failed = true;
            }
        }
    }
    let stop = run_enrolled_pass(vault_dir, &roots.enroll, args.batch_size, args.lock_timeout)?;
    let (code, clean) = commit_status(stop);
    if clean && !unit_failed {
        file.bootstrap = Bootstrap::Complete;
        write_enrollment_file(vault_dir, &file)?;
    }
    if host == SupervisorHost::Windows && !no_supervisor {
        eprintln!("{}", windows_schedule_note(file.interval_secs));
    }
    report_enrollment(json, ndjson, vault_dir, &file)?;
    if unit_failed {
        return Ok(exit_after_unit_failure(code));
    }
    Ok(code)
}

pub(crate) fn command_show(
    home: &Path,
    vault_dir: &Path,
    json: bool,
    ndjson: bool,
    lock_timeout: Duration,
) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    // Lock busy wins over a missing file so a held vault.lock cannot be
    // mistaken for "not enrolled".
    let policy = match read_policy(vault_dir, true, lock_timeout)? {
        PolicyRead::Locked => {
            eprintln!("{BUSY_UPGRADE_HINT}");
            return Ok(crate::exit::BUSY);
        }
        other => other,
    };
    let file = match load_enrollment_file(&enrollment_path(vault_dir))? {
        Some(file) => file,
        None => bail!("not enrolled; preview with `trace-vault enroll`, then `enroll --commit`"),
    };
    validate_enrollment(&file, &home)?;
    let prepared = Prepared {
        providers: file.providers.clone(),
        explicit: file.explicit_roots.clone(),
        exclude: file.exclude_roots.clone(),
        provider_intervals: file.provider_intervals.clone(),
    };
    let roots = resolve_roots(&home, &prepared, file.include_bots, &policy);
    let (last_run_id, last_run_state) = match &policy {
        PolicyRead::Ready(ready) => (ready.last_run_id.clone(), ready.last_run_state.clone()),
        _ => (None, None),
    };
    let payload = serde_json::json!({
        "enrollment": file.clone(),
        "supervisor": file.supervisor.clone(),
        "enroll": roots.enroll.iter().map(root_json).collect::<Vec<_>>(),
        "skipped_missing": roots.skipped_missing.iter().map(root_json).collect::<Vec<_>>(),
        "refused": roots.refused.iter().map(refused_json).collect::<Vec<_>>(),
        "last_run_id": last_run_id.clone(),
        "last_run_state": last_run_state.clone(),
    });
    crate::print_out(json, ndjson, &payload, || {
        println!("enrollment: {}", enrollment_path(vault_dir).display());
        println!("version: {}", file.version);
        println!("scope: {}", file.scope);
        println!("include_bots: {}", file.include_bots);
        println!("interval_secs: {}", file.interval_secs);
        println!("bootstrap: {}", bootstrap_label(file.bootstrap));
        if !file.provider_intervals.is_empty() {
            println!("provider_intervals:");
            for (provider, secs) in &file.provider_intervals {
                println!("  {provider} {secs}");
            }
        }
        println!("providers: {}", file.providers.join(" "));
        println!("explicit_roots:");
        print_path_list(&file.explicit_roots);
        println!("exclude_roots:");
        print_path_list(&file.exclude_roots);
        match &file.supervisor.0 {
            None => println!("supervisor: null"),
            Some(unit) => println!(
                "supervisor: {}",
                serde_json::to_string(unit).unwrap_or_else(|_| "{}".to_string())
            ),
        }
        println!("live:");
        if roots.enroll.is_empty() {
            println!("  (none)");
        }
        for root in &roots.enroll {
            println!(
                "  {:<13} {:<10} {:<16} {}",
                root.provider,
                root.class,
                origin_label(root.origin),
                root.path.display()
            );
        }
        match (&last_run_id, &last_run_state) {
            (Some(id), state) => {
                println!("last_run={id} state={}", state.as_deref().unwrap_or(""));
            }
            _ => println!("last_run=(none)"),
        }
    })?;
    Ok(0)
}

pub(crate) fn command_unenroll(vault_dir: &Path) -> Result<i32> {
    let path = enrollment_path(vault_dir);
    if !path.exists() {
        let _ = fs::remove_file(attempts_path(vault_dir));
        remove_supervisor_logs(vault_dir);
        return Ok(0);
    }
    let text = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let file: EnrollmentFile = serde_json::from_slice(&text)
        .with_context(|| format!("enrollment file is corrupt: {}", path.display()))?;
    if file.version != 1 {
        bail!("enrollment version {} is unsupported", file.version);
    }
    if let Some(unit) = &file.supervisor.0 {
        // A missing unit still drops the policy. Evidence files are not the unit.
        release_unit(unit, true)?;
    }
    fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
    let _ = fs::remove_file(attempts_path(vault_dir));
    remove_supervisor_logs(vault_dir);
    Ok(0)
}

pub(crate) fn command_sync_enrolled(home: &Path, vault_dir: &Path, args: &SyncArgs) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    let path = enrollment_path(vault_dir);
    // Exit 0: a scheduled job left behind by an interrupted `unenroll` must
    // not report failure every interval.
    let Some(file) = load_enrollment_file(&path)? else {
        println!("not enrolled; `trace-vault enroll --commit` enrolls this machine");
        return Ok(0);
    };
    validate_enrollment(&file, &home)?;
    let limited = providers_to_run(&file, vault_dir)?;
    if let Some(run) = &limited {
        if run.is_empty() && file.explicit_roots.is_empty() {
            eprintln!("event=interval_skip");
            return Ok(0);
        }
    }
    let policy = match read_policy(vault_dir, false, args.lock_timeout)? {
        PolicyRead::Locked => {
            eprintln!("event=lock_busy");
            return Ok(0);
        }
        other => other,
    };
    let prepared = Prepared {
        providers: file.providers.clone(),
        explicit: file.explicit_roots.clone(),
        exclude: file.exclude_roots.clone(),
        provider_intervals: file.provider_intervals.clone(),
    };
    let roots = resolve_roots(&home, &prepared, file.include_bots, &policy);
    let mut ordered = if args.only_roots.is_empty() {
        ordered_enroll(&roots.enroll)
    } else {
        narrow_enrolled(&roots.enroll, &args.only_roots)?
    };
    if let Some(run) = &limited {
        ordered.retain(|root| match file.provider_intervals.get(&root.provider) {
            Some(_) => run.contains(&root.provider),
            None => true,
        });
        if ordered.is_empty() {
            eprintln!("event=interval_skip");
            return Ok(0);
        }
        let mut attempted: Vec<String> = ordered.iter().map(|root| root.provider.clone()).collect();
        attempted.sort();
        attempted.dedup();
        record_attempts(vault_dir, &attempted)?;
    }
    eprint_paths(&ordered);
    let stop = run_enrolled_pass(vault_dir, &ordered, args.batch_size, args.lock_timeout)?;
    // A resumed bootstrap completes on the first clean pass over every
    // enrolled root. A `--root` pass covers only part of the set.
    let clean = matches!(stop, PassStop::Completed { any_error: false });
    if clean && file.bootstrap == Bootstrap::InProgress && args.only_roots.is_empty() {
        complete_bootstrap(vault_dir, &file)?;
    }
    Ok(sync_status(stop))
}

/// Mark `loaded` complete unless the policy changed on disk during the pass.
/// A concurrent `enroll --commit` or `unenroll` wins.
fn complete_bootstrap(vault_dir: &Path, loaded: &EnrollmentFile) -> Result<()> {
    if load_enrollment_file(&enrollment_path(vault_dir))?.as_ref() != Some(loaded) {
        return Ok(());
    }
    let mut file = loaded.clone();
    file.bootstrap = Bootstrap::Complete;
    write_enrollment_file(vault_dir, &file)
}

fn preflight(args: &EnrollArgs, home: &Path) -> Result<Prepared> {
    if args.interval_secs < 15 {
        bail!("--interval-secs must be at least 15");
    }
    let mut explicit = Vec::new();
    for root in &args.roots {
        explicit.push(accepted_explicit_root(root, home)?);
    }
    let mut exclude = Vec::new();
    for root in &args.exclude_roots {
        exclude.push(accepted_exclude_root(root)?);
    }
    Ok(Prepared {
        providers: canonical_provider_set(&args.providers)?,
        explicit: dedupe_paths(explicit),
        exclude: dedupe_paths(exclude),
        provider_intervals: checked_intervals(&args.provider_intervals)?,
    })
}

fn checked_intervals(raw: &[String]) -> Result<BTreeMap<String, u64>> {
    let mut out = BTreeMap::new();
    for item in raw {
        let (name, secs) = item
            .split_once('=')
            .with_context(|| format!("--provider-interval must be provider=seconds, got {item}"))?;
        let secs: u64 = secs
            .trim()
            .parse()
            .with_context(|| format!("--provider-interval seconds are not a number: {item}"))?;
        if secs < 15 {
            bail!("--provider-interval must be at least 15");
        }
        let id = canonical_one(name)?.to_string();
        out.insert(id, secs);
    }
    Ok(out)
}

/// Missing paths fail before canonicalize. A symlink, a trailing slash, or
/// `..` that lands on a refused directory is the same refusal.
fn accepted_explicit_root(path: &Path, home: &Path) -> Result<PathBuf> {
    if !path.exists() {
        bail!("--root does not exist: {}", path.display());
    }
    if !path.is_dir() {
        bail!("--root is not a directory: {}", path.display());
    }
    let canon = path
        .canonicalize()
        .with_context(|| format!("canonicalize {}", path.display()))?;
    if let Some(why) = root_refusal(&canon, home) {
        bail!(
            "--root is refused because {why}: {}; enroll a store directory below it",
            path.display()
        );
    }
    Ok(canon)
}

/// Why a canonical path cannot be an enrolled root: home, `/`, a directory
/// that contains home, or a mount point.
fn root_refusal(canon: &Path, home: &Path) -> Option<&'static str> {
    if home.canonicalize().is_ok_and(|home| canon == home) {
        return Some("it is the home directory");
    }
    if Path::new("/")
        .canonicalize()
        .is_ok_and(|fs_root| canon == fs_root)
    {
        return Some("it is the filesystem root");
    }
    walk_root_refusal(canon, Some(home))
}

fn accepted_exclude_root(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        bail!("--exclude-root does not exist: {}", path.display());
    }
    path.canonicalize()
        .with_context(|| format!("canonicalize {}", path.display()))
}

fn canonical_provider_set(names: &[String]) -> Result<Vec<String>> {
    if names.is_empty() {
        return Ok(ENROLLABLE_PROVIDERS
            .iter()
            .map(|id| (*id).to_string())
            .collect());
    }
    let mut chosen = Vec::new();
    for name in names {
        let id = canonical_one(name)?;
        if !chosen.contains(&id) {
            chosen.push(id);
        }
    }
    let mut ordered = Vec::new();
    for id in ENROLLABLE_PROVIDERS {
        if chosen.iter().any(|got| got == id) {
            ordered.push((*id).to_string());
        }
    }
    Ok(ordered)
}

fn canonical_one(name: &str) -> Result<&'static str> {
    let lower = name.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "generic" | "generic_cli") {
        bail!("provider `{name}` has no store and cannot be enrolled");
    }
    let aliased = match lower.as_str() {
        "claude" => "claude-code",
        "opencode2" => "opencode",
        other => other,
    };
    ENROLLABLE_PROVIDERS
        .iter()
        .copied()
        .find(|id| *id == aliased)
        .with_context(|| format!("provider `{name}` is not enrollable"))
}

fn validate_enrollment(file: &EnrollmentFile, home: &Path) -> Result<()> {
    if file.version != 1 {
        bail!("enrollment version {} is unsupported", file.version);
    }
    if file.scope != "desktop" {
        bail!("enrollment scope `{}` is unsupported", file.scope);
    }
    if file.providers.is_empty() {
        bail!("enrollment providers are empty");
    }
    for provider in &file.providers {
        if !ENROLLABLE_PROVIDERS.contains(&provider.as_str()) {
            bail!("enrollment provider `{provider}` is outside the enrollable set");
        }
    }
    for (provider, secs) in &file.provider_intervals {
        if !ENROLLABLE_PROVIDERS.contains(&provider.as_str()) {
            bail!("enrollment provider `{provider}` is outside the enrollable set");
        }
        if *secs < 15 {
            bail!("enrollment provider interval for {provider} must be at least 15");
        }
    }
    for root in &file.explicit_roots {
        if !root.exists() {
            continue;
        }
        let canon = root
            .canonicalize()
            .with_context(|| format!("canonicalize {}", root.display()))?;
        if let Some(why) = root_refusal(&canon, home) {
            bail!(
                "enrollment explicit root is refused because {why}: {}; \
                 re-run `trace-vault enroll --commit` with a store directory below it",
                root.display()
            );
        }
    }
    Ok(())
}

fn resolve_roots(
    home: &Path,
    prepared: &Prepared,
    include_bots: bool,
    policy: &PolicyRead,
) -> MachineRoots {
    let (known, exclude_providers, exclude_path_substrings) = match policy {
        PolicyRead::Ready(ready) => (
            ready.known.clone(),
            ready.exclude_providers.clone(),
            ready.exclude_path_substrings.clone(),
        ),
        PolicyRead::Absent | PolicyRead::Locked => (Vec::new(), Vec::new(), Vec::new()),
    };
    let opts = MachineRootsOpts {
        providers: prepared.providers.clone(),
        include_bots,
        explicit_roots: prepared.explicit.clone(),
        exclude_roots: prepared.exclude.clone(),
        exclude_providers,
        exclude_path_substrings,
    };
    let mut roots = machine_roots_in(home, &known, &opts);
    // machine_roots compares exclude paths by exact string. Stored paths are
    // canonical, so a symlink or trailing slash still has to drop the root.
    roots.enroll.retain(|root| {
        !prepared
            .exclude
            .iter()
            .any(|excluded| paths_match(&root.path, excluded))
    });
    roots
}

/// Keep only paths [`machine_roots_in`] already returned.
/// The recording upsert is `run_ingest` with the default `record_roots: true`.
/// A miss must stay an error so it cannot fall through to that call.
fn narrow_enrolled(roots: &[MachineRoot], only: &[PathBuf]) -> Result<Vec<MachineRoot>> {
    let mut matched = Vec::new();
    for want in only {
        let hits: Vec<MachineRoot> = roots
            .iter()
            .filter(|root| paths_match(&root.path, want))
            .cloned()
            .collect();
        if hits.is_empty() {
            bail!("--root is not an enrolled path: {}", want.display());
        }
        for hit in hits {
            if !matched.iter().any(|got: &MachineRoot| got.path == hit.path) {
                matched.push(hit);
            }
        }
    }
    Ok(ordered_enroll(&matched))
}

/// JSONL providers, then SQLite-cost providers, then operator-labeled paths.
/// The provider name picks the bucket. This does not open the store.
fn split_jsonl_first(
    roots: &[MachineRoot],
) -> (Vec<MachineRoot>, Vec<MachineRoot>, Vec<MachineRoot>) {
    let mut jsonl = Vec::new();
    let mut sqlite_cost = Vec::new();
    let mut operator = Vec::new();
    for provider in JSONL_PROVIDERS {
        jsonl.extend(
            roots
                .iter()
                .filter(|root| root.provider == *provider)
                .cloned(),
        );
    }
    for provider in SQLITE_PROVIDERS {
        sqlite_cost.extend(
            roots
                .iter()
                .filter(|root| root.provider == *provider)
                .cloned(),
        );
    }
    operator.extend(
        roots
            .iter()
            .filter(|root| {
                !JSONL_PROVIDERS.contains(&root.provider.as_str())
                    && !SQLITE_PROVIDERS.contains(&root.provider.as_str())
            })
            .cloned(),
    );
    operator.sort_by(|left, right| left.path.cmp(&right.path));
    (jsonl, sqlite_cost, operator)
}

fn ordered_enroll(roots: &[MachineRoot]) -> Vec<MachineRoot> {
    let (jsonl, sqlite_cost, operator) = split_jsonl_first(roots);
    jsonl
        .into_iter()
        .chain(sqlite_cost)
        .chain(operator)
        .collect()
}

fn run_enrolled_pass(
    vault_dir: &Path,
    roots: &[MachineRoot],
    batch_size: usize,
    lock_timeout: Duration,
) -> Result<PassStop> {
    let ordered = ordered_enroll(roots);
    let mut any_inserted = false;
    let mut any_error = false;
    let mut never_derived = false;
    let mut saw_vault = false;

    for root in ordered {
        let mut vault = match open_for_ingest(vault_dir, lock_timeout) {
            OpenForIngest::Locked => {
                eprintln!("event=lock_busy");
                log_pass(vault_dir, "lock_busy", "lock");
                return Ok(PassStop::LockBusy { any_error });
            }
            OpenForIngest::Failed(err) => return Err(err),
            OpenForIngest::Ready(vault) => vault,
        };
        if !saw_vault {
            never_derived = !vault.has_derivation()?;
            saw_vault = true;
        }
        eprintln!(
            "event=root_start provider={} path={}",
            root.provider,
            root.path.display()
        );
        let outcome = ingest_one(&mut vault, &root, batch_size)?;
        any_inserted |= outcome.inserted > 0;
        any_error |= outcome.failed;
        drop(vault); // releases vault.lock before the next root
        log_root(vault_dir, &root, &outcome);
    }

    if saw_vault && (any_inserted || never_derived) {
        let vault = match Vault::open_with_lock_timeout(vault_dir, lock_timeout) {
            Ok(vault) => vault,
            Err(StoreError::Busy { .. }) => {
                eprintln!("event=lock_busy");
                log_pass(vault_dir, "lock_busy", "lock");
                return Ok(PassStop::LockBusy { any_error });
            }
            Err(err) => return Err(err.into()),
        };
        if let Err(err) = vault.rebuild_derived() {
            drop(vault);
            if matches!(err, StoreError::Busy { .. }) {
                eprintln!("event=lock_busy");
                log_pass(vault_dir, "lock_busy", "lock");
                return Ok(PassStop::LockBusy { any_error });
            }
            log_pass(vault_dir, "rebuild_failed", "rebuild");
            return Ok(PassStop::RebuildFailed { any_error });
        }
        drop(vault);
    }
    Ok(PassStop::Completed { any_error })
}

fn open_for_ingest(vault_dir: &Path, lock_timeout: Duration) -> OpenForIngest {
    let opened = if vault_dir.join("vault.sqlite3").is_file() {
        Vault::open_with_lock_timeout(vault_dir, lock_timeout)
    } else {
        Vault::init_with_lock_timeout(vault_dir, lock_timeout)
    };
    match opened {
        Ok(vault) => OpenForIngest::Ready(vault),
        Err(StoreError::Busy { .. }) => OpenForIngest::Locked,
        Err(err) => OpenForIngest::Failed(err.into()),
    }
}

fn ingest_one(vault: &mut Vault, root: &MachineRoot, batch_size: usize) -> Result<OneRoot> {
    let mut cfg = IngestConfig {
        roots: vec![root.path.clone()],
        batch_size,
        fail_fast: false,
        record_roots: false,
        ..IngestConfig::default()
    };
    // A conventional or bot root is that provider's store, whatever its path
    // looks like. Operator roots (`tracked`, `explicit`) are classified.
    if ENROLLABLE_PROVIDERS.contains(&root.provider.as_str()) {
        cfg.providers = Some(vec![root.provider.clone()]);
    }
    bind_dsh_roots(&mut cfg, Some(root.provider.as_str()));
    let providers = vault.get_config("exclude_providers")?;
    let paths = vault.get_config("exclude_path_substrings")?;
    cfg.merge_exclusions_from_vault(providers.as_deref(), paths.as_deref());
    let out = ingest(vault, &cfg).map_err(|err| anyhow::anyhow!(err))?;
    for err in &out.errors {
        eprintln!("warn: {err}");
    }
    let (included, skipped, rejected) = out.discovery_counts();
    let dropped = out.sources_all_skipped();
    let failed = !out.errors.is_empty() || dropped;
    let error_class = if !failed {
        "none"
    } else if !out.errors.is_empty() {
        "ingest"
    } else {
        "skipped"
    };
    Ok(OneRoot {
        inserted: out.stats.inserted,
        previously_seen: out.stats.previously_seen,
        failed,
        included,
        skipped,
        rejected,
        error_class: error_class.to_string(),
    })
}

/// The bool is true only for a clean pass. That is the only time bootstrap
/// becomes `complete`. A failed pass leaves the file at `in_progress`.
fn commit_status(stop: PassStop) -> (i32, bool) {
    match stop {
        PassStop::LockBusy { any_error: false } => (crate::exit::BUSY, false),
        PassStop::LockBusy { any_error: true } => (2, false),
        PassStop::RebuildFailed { any_error } => (rebuild_failed(any_error), false),
        PassStop::Completed { any_error: false } => (0, true),
        PassStop::Completed { any_error: true } => (2, false),
    }
}

fn sync_status(stop: PassStop) -> i32 {
    match stop {
        PassStop::LockBusy { any_error: false } => 0,
        PassStop::LockBusy { any_error: true } => 2,
        PassStop::RebuildFailed { any_error } => rebuild_failed(any_error),
        PassStop::Completed { any_error: false } => 0,
        PassStop::Completed { any_error: true } => 2,
    }
}

fn rebuild_failed(any_error: bool) -> i32 {
    // Ingest errors do not change this exit. Bootstrap stays in progress.
    eprintln!("event=rebuild_failed any_error={any_error}");
    2
}

fn read_policy(vault_dir: &Path, with_status: bool, lock_timeout: Duration) -> Result<PolicyRead> {
    // A missing database must not take vault.lock or create the file.
    if !vault_dir.join("vault.sqlite3").is_file() {
        return Ok(PolicyRead::Absent);
    }
    // Read-only: no vault.lock, so a running pass does not block a preview.
    // Only a one-time schema upgrade waits for the lock.
    let vault = match crate::open_reader(vault_dir, lock_timeout) {
        Ok(vault) => vault,
        Err(StoreError::Busy { .. }) => return Ok(PolicyRead::Locked),
        Err(err) => return Err(err.into()),
    };
    let known = vault.known_roots()?;
    let mut cfg = IngestConfig::default();
    cfg.merge_exclusions_from_vault(
        vault.get_config("exclude_providers")?.as_deref(),
        vault.get_config("exclude_path_substrings")?.as_deref(),
    );
    let (last_run_id, last_run_state) = if with_status {
        let status = vault.status()?;
        (status.last_run_id, status.last_run_state)
    } else {
        (None, None)
    };
    let ready = OpenedPolicy {
        known,
        exclude_providers: cfg.exclude_providers,
        exclude_path_substrings: cfg.exclude_path_substrings,
        last_run_id,
        last_run_state,
    };
    drop(vault);
    Ok(PolicyRead::Ready(ready))
}

fn new_enrollment(prepared: &Prepared, args: &EnrollArgs) -> EnrollmentFile {
    EnrollmentFile {
        version: 1,
        scope: "desktop".to_string(),
        include_bots: args.include_bots,
        interval_secs: args.interval_secs,
        providers: prepared.providers.clone(),
        explicit_roots: prepared.explicit.clone(),
        exclude_roots: prepared.exclude.clone(),
        // Null until the unit is loaded. A failed install must leave this null.
        supervisor: Supervisor(None),
        bootstrap: Bootstrap::InProgress,
        provider_intervals: prepared.provider_intervals.clone(),
        // This process, not a `PATH` lookup. The unit execs the same path.
        binary: std::env::current_exe()
            .ok()
            .map(|path| path.display().to_string()),
        created_at: Some(tv_domain::time::now_utc().to_rfc3339()),
    }
}

fn write_enrollment_file(vault_dir: &Path, file: &EnrollmentFile) -> Result<()> {
    ensure_vault_dir(vault_dir)?;
    let path = enrollment_path(vault_dir);
    let mut body = serde_json::to_vec_pretty(file)?;
    body.push(b'\n');
    let tmp = vault_dir.join("enrollment.json.tmp");
    write_owner_file(&tmp, &body)?;
    fs::rename(&tmp, &path).with_context(|| format!("rename {}", path.display()))?;
    set_owner_file(&path);
    Ok(())
}

fn load_enrollment_file(path: &Path) -> Result<Option<EnrollmentFile>> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let file = serde_json::from_slice(&text)
        .with_context(|| format!("enrollment file is corrupt: {}", path.display()))?;
    Ok(Some(file))
}

fn emit_preview(
    vault_dir: &Path,
    args: &EnrollArgs,
    roots: &MachineRoots,
    vault_will_be_created: bool,
    json: bool,
    ndjson: bool,
) -> Result<()> {
    let (identity, label_provisional) = supervisor_identity_path(vault_dir)?;
    let suffix = label_suffix(&identity)?;
    let intervals = checked_intervals(&args.provider_intervals)?;
    let view = PreviewView {
        vault: vault_dir,
        include_bots: args.include_bots,
        interval_secs: args.interval_secs,
        provider_intervals: &intervals,
        label: unit_label(host_supervisor(), &suffix),
        label_provisional,
        vault_will_be_created,
        roots,
    };
    let payload = preview_value(&view);
    crate::print_out(json, ndjson, &payload, || {
        print!("{}", preview_human(&view));
    })
}

fn preview_human(view: &PreviewView<'_>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "enroll dry-run");
    let _ = writeln!(out, "vault: {}", view.vault.display());
    let _ = writeln!(out, "scope: desktop");
    let _ = writeln!(out, "include_bots: {}", view.include_bots);
    out.push_str("would enroll:\n");
    if view.roots.enroll.is_empty() {
        out.push_str("  (none)\n");
    }
    for root in &view.roots.enroll {
        let _ = writeln!(
            out,
            "  {:<13} {:<10} {:<16} {}",
            root.provider,
            root.class,
            origin_label(root.origin),
            root.path.display()
        );
    }
    out.push_str("skipped missing:\n");
    if view.roots.skipped_missing.is_empty() {
        out.push_str("  (none)\n");
    }
    for root in &view.roots.skipped_missing {
        let _ = writeln!(
            out,
            "  {:<13} {:<10} {}",
            root.provider,
            root.class,
            root.path.display()
        );
    }
    out.push_str("refused:\n");
    if view.roots.refused.is_empty() {
        out.push_str("  (none)\n");
    }
    for root in &view.roots.refused {
        let _ = writeln!(
            out,
            "  {:<13} {:<10} {:<16} {}  {}",
            root.provider,
            root.class,
            origin_label(root.origin),
            root.path.display(),
            root.reason
        );
    }
    let _ = writeln!(out, "supervisor: null");
    let _ = writeln!(out, "label: {}", view.label);
    let _ = writeln!(out, "interval_secs: {}", view.interval_secs);
    if !view.provider_intervals.is_empty() {
        out.push_str("provider_intervals:\n");
        for (provider, secs) in view.provider_intervals {
            let _ = writeln!(out, "  {provider} {secs}");
        }
    }
    if view.label_provisional {
        out.push_str("label is provisional\n");
    }
    if view.vault_will_be_created {
        out.push_str("vault will be created on --commit\n");
    }
    out.push_str("no session contents read\n");
    out
}

fn preview_value(view: &PreviewView<'_>) -> serde_json::Value {
    serde_json::json!({
        "dry_run": true,
        "vault": view.vault,
        "include_bots": view.include_bots,
        "interval_secs": view.interval_secs,
        "provider_intervals": view.provider_intervals,
        "label": view.label,
        "label_provisional": view.label_provisional,
        "enroll": view.roots.enroll.iter().map(root_json).collect::<Vec<_>>(),
        "skipped_missing": view.roots.skipped_missing.iter().map(root_json).collect::<Vec<_>>(),
        "refused": view.roots.refused.iter().map(refused_json).collect::<Vec<_>>(),
    })
}

fn root_json(root: &MachineRoot) -> serde_json::Value {
    serde_json::json!({
        "provider": root.provider,
        "class": root.class,
        "origin": origin_label(root.origin),
        "path": root.path,
    })
}

fn refused_json(root: &RefusedRoot) -> serde_json::Value {
    serde_json::json!({
        "provider": root.provider,
        "class": root.class,
        "origin": origin_label(root.origin),
        "path": root.path,
        "reason": root.reason,
    })
}

fn origin_label(origin: RootOrigin) -> &'static str {
    match origin {
        RootOrigin::Conventional => "conventional",
        RootOrigin::AlreadyTracked => "already-tracked",
        RootOrigin::Explicit => "explicit",
        RootOrigin::Bot => "bot",
    }
}

fn eprint_paths(roots: &[MachineRoot]) {
    eprintln!("enroll paths:");
    if roots.is_empty() {
        eprintln!("  (none)");
        return;
    }
    for root in roots {
        eprintln!(
            "  {:<13} {:<10} {:<16} {}",
            root.provider,
            root.class,
            origin_label(root.origin),
            root.path.display()
        );
    }
}

fn print_path_list(paths: &[PathBuf]) {
    if paths.is_empty() {
        println!("  (none)");
        return;
    }
    for path in paths {
        println!("  {}", path.display());
    }
}

fn enrollment_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("enrollment.json")
}

fn attempts_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("enrollment-attempts.json")
}

fn bootstrap_label(state: Bootstrap) -> &'static str {
    match state {
        Bootstrap::InProgress => "in_progress",
        Bootstrap::Complete => "complete",
    }
}

/// `None` means every resolved root runs. `Some` is the provider set that is
/// due. An in-progress bootstrap ignores intervals so a killed pass resumes.
fn providers_to_run(file: &EnrollmentFile, vault_dir: &Path) -> Result<Option<BTreeSet<String>>> {
    if file.provider_intervals.is_empty() || file.bootstrap == Bootstrap::InProgress {
        return Ok(None);
    }
    let attempts = load_attempts(&attempts_path(vault_dir))?;
    let now = tv_domain::time::now_utc().timestamp();
    let mut run = BTreeSet::new();
    for provider in &file.providers {
        if let Some(secs) = file.provider_intervals.get(provider) {
            let previous = attempts.get(provider).copied().unwrap_or(0);
            if now.saturating_sub(previous) >= *secs as i64 {
                run.insert(provider.clone());
            }
        } else {
            run.insert(provider.clone());
        }
    }
    Ok(Some(run))
}

fn load_attempts(path: &Path) -> Result<BTreeMap<String, i64>> {
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let text = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&text)
        .with_context(|| format!("attempt file is corrupt: {}", path.display()))?;
    let Some(map) = value.as_object() else {
        bail!("attempt file is corrupt: {}", path.display());
    };
    let mut out = BTreeMap::new();
    for (provider, stamp) in map {
        if let Some(secs) = stamp.as_i64() {
            out.insert(provider.clone(), secs);
        }
    }
    Ok(out)
}

fn record_attempts(vault_dir: &Path, providers: &[String]) -> Result<()> {
    if providers.is_empty() {
        return Ok(());
    }
    ensure_vault_dir(vault_dir)?;
    let path = attempts_path(vault_dir);
    let mut attempts = load_attempts(&path)?;
    let now = tv_domain::time::now_utc().timestamp();
    for provider in providers {
        attempts.insert(provider.clone(), now);
    }
    let mut body = serde_json::to_vec_pretty(&attempts)?;
    body.push(b'\n');
    let tmp = vault_dir.join("enrollment-attempts.json.tmp");
    write_owner_file(&tmp, &body)?;
    fs::rename(&tmp, &path).with_context(|| format!("rename {}", path.display()))?;
    set_owner_file(&path);
    Ok(())
}

fn ensure_vault_dir(vault_dir: &Path) -> Result<()> {
    fs::create_dir_all(vault_dir).with_context(|| format!("create {}", vault_dir.display()))?;
    set_owner_dir(vault_dir);
    Ok(())
}

fn write_owner_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    file.write_all(bytes)?;
    set_owner_file(path);
    Ok(())
}

fn set_owner_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn set_owner_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn canonical_existing(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("canonicalize {}", path.display()))
}

fn paths_match(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        if !out.iter().any(|got| got == &path) {
            out.push(path);
        }
    }
    out
}

/// Ingest exit 2 wins over a unit-install failure. A bad pass must not be
/// reported as a clean supervisor failure.
fn exit_after_unit_failure(pass_code: i32) -> i32 {
    if pass_code == 2 {
        2
    } else {
        1
    }
}

fn report_enrollment(
    json: bool,
    ndjson: bool,
    vault_dir: &Path,
    file: &EnrollmentFile,
) -> Result<()> {
    let path = enrollment_path(vault_dir);
    crate::print_out(json, ndjson, file, || {
        println!("wrote {}", path.display());
        match &file.supervisor.0 {
            None => println!("supervisor: null"),
            Some(unit) => println!(
                "supervisor: {} {} {}",
                supervisor_kind_label(unit.kind),
                unit.label,
                unit.unit_path.display()
            ),
        }
    })
}

fn supervisor_kind_label(kind: SupervisorKind) -> &'static str {
    match kind {
        SupervisorKind::Launchd => "launchd",
        SupervisorKind::Systemd => "systemd",
    }
}

fn windows_schedule_note(interval_secs: u64) -> String {
    format!(
        "schedule \"trace-vault sync --enrolled\" in Task Scheduler as a oneshot every {interval_secs}s and do not overlap writers"
    )
}

fn host_supervisor() -> SupervisorHost {
    #[cfg(test)]
    if let Some(host) = seam_host() {
        return host;
    }
    if cfg!(windows) {
        SupervisorHost::Windows
    } else if cfg!(target_os = "macos") {
        SupervisorHost::Launchd
    } else {
        SupervisorHost::Systemd
    }
}

/// Directory exists: hash `canonicalize` (symlinks included). Otherwise hash
/// the absolute path with `.` and `..` removed and do not walk symlinks.
fn supervisor_identity_path(vault_dir: &Path) -> Result<(PathBuf, bool)> {
    if vault_dir.exists() {
        return Ok((canonical_existing(vault_dir)?, false));
    }
    Ok((lexical_absolute(vault_dir)?, true))
}

fn lexical_absolute(path: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(path).with_context(|| format!("absolute {}", path.display()))?;
    Ok(normalize_lexical(&abs))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir => out.push(comp),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn label_suffix(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .with_context(|| format!("vault path is not utf-8: {}", path.display()))?;
    let hex = tv_domain::hash::ContentHash::sha256_bytes(text.as_bytes()).hex;
    Ok(hex[..8].to_string())
}

fn unit_label(host: SupervisorHost, suffix: &str) -> String {
    match host {
        SupervisorHost::Launchd => format!("com.trace-vault.sync.{suffix}"),
        SupervisorHost::Systemd | SupervisorHost::Windows => {
            format!("trace-vault-sync-{suffix}")
        }
    }
}

fn launch_agents_dir(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents")
}

/// Default user unit dir. `XDG_CONFIG_HOME` is ignored: the wants-symlink
/// check has to see the directory just written, and enroll may only touch
/// the home it was given.
fn systemd_user_dir(home: &Path) -> PathBuf {
    home.join(".config/systemd/user")
}

fn install_supervisor(
    home: &Path,
    vault_dir: &Path,
    file: &EnrollmentFile,
    host: SupervisorHost,
) -> Result<SupervisorUnit> {
    let binary = std::env::current_exe().context("locate current executable")?;
    let bin_arg = binary
        .to_str()
        .context("current executable path is not utf-8")?
        .to_string();
    // The vault directory already exists. Hash the canonical path so a
    // symlink and its target share one label.
    let (identity, _) = supervisor_identity_path(vault_dir)?;
    let suffix = label_suffix(&identity)?;
    let label = unit_label(host, &suffix);
    let vault_arg = identity
        .to_str()
        .with_context(|| format!("vault path is not utf-8: {}", identity.display()))?
        .to_string();
    match host {
        SupervisorHost::Windows => bail!("this host does not install a supervisor unit"),
        SupervisorHost::Launchd => {
            install_launchd(home, &label, &bin_arg, &vault_arg, file.interval_secs)
        }
        SupervisorHost::Systemd => {
            install_systemd(home, &label, &bin_arg, &vault_arg, file.interval_secs)
        }
    }
}

fn install_launchd(
    home: &Path,
    label: &str,
    binary: &str,
    vault: &str,
    interval_secs: u64,
) -> Result<SupervisorUnit> {
    let dir = launch_agents_dir(home);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let plist_path = dir.join(format!("{label}.plist"));
    // Any `?` after the path exists, including a spawn error, drops this and
    // removes the plist. `write_owner_file` stays a plain write.
    let mut guard = InstallGuard::arm(SupervisorUnit {
        kind: SupervisorKind::Launchd,
        label: label.to_string(),
        unit_path: plist_path.clone(),
    });
    let body = render_launchd_plist(label, binary, vault, interval_secs);
    write_owner_file(&plist_path, body.as_bytes())?;
    let domain = gui_domain();
    let service = format!("{domain}/{label}");
    // A rewrite bootouts the loaded job first. Missing is not a failure.
    let _ = run_tool("launchctl", &["bootout", &service]);
    let plist_arg = plist_path.display().to_string();
    let boot = run_tool("launchctl", &["bootstrap", &domain, &plist_arg])?;
    if !boot.ok() {
        bail!("launchctl bootstrap failed: {}", boot.stderr.trim());
    }
    Ok(guard.disarm())
}

fn install_systemd(
    home: &Path,
    label: &str,
    binary: &str,
    vault: &str,
    interval_secs: u64,
) -> Result<SupervisorUnit> {
    let dir = systemd_user_dir(home);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let service_path = dir.join(format!("{label}.service"));
    let timer_path = dir.join(format!("{label}.timer"));
    let mut guard = InstallGuard::arm(SupervisorUnit {
        kind: SupervisorKind::Systemd,
        label: label.to_string(),
        unit_path: timer_path.clone(),
    });
    write_owner_file(
        &service_path,
        render_systemd_service(binary, vault).as_bytes(),
    )?;
    write_owner_file(&timer_path, render_systemd_timer(interval_secs).as_bytes())?;
    let timer_unit = format!("{label}.timer");
    let reload = run_tool("systemctl", &["--user", "daemon-reload"])?;
    if !reload.ok() {
        bail!("systemctl daemon-reload failed: {}", reload.stderr.trim());
    }
    let enable = run_tool("systemctl", &["--user", "enable", "--now", &timer_unit])?;
    // Exit 0 is not enough. The timer is installed only when enable linked it
    // under timers.target.wants. The service is never enabled or started.
    if !enable.ok() || !systemd_timer_wants_link(&dir, label) {
        bail!(
            "systemd timer {label} was not installed (enable status {:?})",
            enable.code
        );
    }
    Ok(guard.disarm())
}

/// Armed until bootstrap or the wants symlink succeeds. Drop stops the label
/// and deletes its unit files, including a partial write.
struct InstallGuard {
    unit: Option<SupervisorUnit>,
}

impl InstallGuard {
    fn arm(unit: SupervisorUnit) -> Self {
        Self { unit: Some(unit) }
    }

    fn disarm(&mut self) -> SupervisorUnit {
        self.unit.take().expect("install guard disarmed twice")
    }
}

impl Drop for InstallGuard {
    fn drop(&mut self) {
        if let Some(unit) = self.unit.take() {
            let _ = release_unit(&unit, false);
        }
    }
}

fn systemd_timer_wants_link(unit_dir: &Path, label: &str) -> bool {
    let path = unit_dir
        .join("timers.target.wants")
        .join(format!("{label}.timer"));
    fs::symlink_metadata(&path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// Stop the label and delete its unit files. `strict` is unenroll: a spawn
/// error or a loaded unit that did not stop leaves the files and returns Err.
/// Install rollback passes false and still deletes.
fn release_unit(unit: &SupervisorUnit, strict: bool) -> Result<()> {
    let stopped = match unit.kind {
        SupervisorKind::Launchd => {
            let target = format!("{}/{}", gui_domain(), unit.label);
            run_tool("launchctl", &["bootout", &target])
        }
        SupervisorKind::Systemd => {
            let timer = format!("{}.timer", unit.label);
            run_tool("systemctl", &["--user", "disable", "--now", &timer])
        }
    };
    match stopped {
        Ok(tool) if tool.ok() || missing_unit(&tool.stderr, &unit.unit_path) => {
            remove_unit_files(unit);
            Ok(())
        }
        Ok(tool) if strict => bail!("unload {}: {}", unit.label, tool.stderr.trim()),
        Ok(tool) => {
            eprintln!("supervisor rollback: {}", tool.stderr.trim());
            remove_unit_files(unit);
            Ok(())
        }
        Err(err) if strict => Err(err),
        Err(err) => {
            eprintln!("supervisor rollback: {err:#}");
            remove_unit_files(unit);
            Ok(())
        }
    }
}

fn missing_unit(stderr: &str, unit_path: &Path) -> bool {
    if !unit_path.exists() {
        return true;
    }
    let lower = stderr.to_ascii_lowercase();
    ["no such", "not found", "does not exist", "not loaded"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Only the unit file named by the label. A recorded path must not be able
/// to point unenroll at `vault.sqlite3` or another evidence file.
fn remove_unit_files(unit: &SupervisorUnit) {
    let expected = match unit.kind {
        SupervisorKind::Launchd => format!("{}.plist", unit.label),
        SupervisorKind::Systemd => format!("{}.timer", unit.label),
    };
    if unit.unit_path.file_name().and_then(|name| name.to_str()) != Some(expected.as_str()) {
        return;
    }
    let _ = fs::remove_file(&unit.unit_path);
    if unit.kind == SupervisorKind::Systemd {
        if let Some(parent) = unit.unit_path.parent() {
            let _ = fs::remove_file(parent.join(format!("{}.service", unit.label)));
            let _ = fs::remove_file(
                parent
                    .join("timers.target.wants")
                    .join(format!("{}.timer", unit.label)),
            );
        }
    }
}

fn render_launchd_plist(label: &str, binary: &str, vault: &str, interval_secs: u64) -> String {
    let label = xml_escape(label);
    let binary = xml_escape(binary);
    let vault = xml_escape(vault);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{binary}</string>\n\
         \t\t<string>--vault</string>\n\
         \t\t<string>{vault}</string>\n\
         \t\t<string>sync</string>\n\
         \t\t<string>--enrolled</string>\n\
         \t</array>\n\
         \t<key>StartInterval</key>\n\
         \t<integer>{interval_secs}</integer>\n\
         \t<key>RunAtLoad</key>\n\
         \t<false/>\n\
         </dict>\n\
         </plist>\n"
    )
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn render_systemd_service(binary: &str, vault: &str) -> String {
    let exec = [
        systemd_arg(binary),
        systemd_arg("--vault"),
        systemd_arg(vault),
        systemd_arg("sync"),
        systemd_arg("--enrolled"),
    ]
    .join(" ");
    format!("[Service]\nType=oneshot\nExecStart={exec}\n")
}

fn render_systemd_timer(interval_secs: u64) -> String {
    format!(
        "[Timer]\nOnActiveSec={interval_secs}s\nOnUnitActiveSec={interval_secs}s\nAccuracySec=1s\nPersistent=false\n\n[Install]\nWantedBy=timers.target\n"
    )
}

fn systemd_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn gui_domain() -> String {
    format!("gui/{}", current_uid())
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { getuid() }
}

#[cfg(unix)]
extern "C" {
    fn getuid() -> u32;
}

#[cfg(not(unix))]
fn current_uid() -> u32 {
    0
}

struct ToolResult {
    code: Option<i32>,
    stderr: String,
}

impl ToolResult {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

fn run_tool(program: &str, args: &[&str]) -> Result<ToolResult> {
    #[cfg(test)]
    {
        seam_run_tool(program, args)
    }
    #[cfg(not(test))]
    {
        let output = std::process::Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("run {program}"))?;
        Ok(ToolResult {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

const SUPERVISOR_LOG_LIMIT: u64 = 1024 * 1024;

struct LogFields<'a> {
    event: &'a str,
    provider: &'a str,
    path: &'a Path,
    inserted: u64,
    previously_seen: u64,
    failed: bool,
    error_class: &'a str,
    included: u64,
    skipped: u64,
    rejected: u64,
}

fn log_root(vault_dir: &Path, root: &MachineRoot, outcome: &OneRoot) {
    append_supervisor_record(
        vault_dir,
        LogFields {
            event: "ingest",
            provider: &root.provider,
            path: &root.path,
            inserted: outcome.inserted,
            previously_seen: outcome.previously_seen,
            failed: outcome.failed,
            error_class: &outcome.error_class,
            included: outcome.included,
            skipped: outcome.skipped,
            rejected: outcome.rejected,
        },
    );
}

fn log_pass(vault_dir: &Path, event: &str, error_class: &str) {
    append_supervisor_record(
        vault_dir,
        LogFields {
            event,
            provider: "-",
            path: Path::new("-"),
            inserted: 0,
            previously_seen: 0,
            failed: false,
            error_class,
            included: 0,
            skipped: 0,
            rejected: 0,
        },
    );
}

fn append_supervisor_record(vault_dir: &Path, fields: LogFields<'_>) {
    let ts = tv_domain::time::now_utc().to_rfc3339();
    let line = format!(
        "{ts} event={} provider={} path={} inserted={} previously_seen={} failed={} error_class={} included={} skipped={} rejected={}\n",
        fields.event,
        one_line(fields.provider),
        one_line(&fields.path.display().to_string()),
        fields.inserted,
        fields.previously_seen,
        fields.failed,
        fields.error_class,
        fields.included,
        fields.skipped,
        fields.rejected,
    );
    if let Err(err) = append_supervisor_log(vault_dir, &line) {
        eprintln!("supervisor log: {err:#}");
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

fn append_supervisor_log(vault_dir: &Path, line: &str) -> Result<()> {
    let path = vault_dir.join("supervisor.log");
    if let Ok(meta) = fs::metadata(&path) {
        let next = meta.len().saturating_add(line.len() as u64);
        if next > SUPERVISOR_LOG_LIMIT {
            // Rename keeps an already-open descriptor on the old inode.
            // Truncating would wipe bytes that reader still has mapped.
            let backup = vault_dir.join("supervisor.log.1");
            fs::rename(&path, &backup).with_context(|| format!("rotate {}", path.display()))?;
        }
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    set_owner_file(&path);
    Ok(())
}

fn remove_supervisor_logs(vault_dir: &Path) {
    for name in ["supervisor.log", "supervisor.log.1"] {
        let _ = fs::remove_file(vault_dir.join(name));
    }
}

#[cfg(test)]
struct SeamState {
    host: SupervisorHost,
    fail_bootstrap: bool,
    /// `run_tool` returns `Err` after recording the call. The unit file is
    /// already on disk by then.
    spawn_error: bool,
    omit_wants_symlink: bool,
    unit_dir: Option<PathBuf>,
    calls: Vec<Vec<String>>,
}

#[cfg(test)]
struct SeamSnapshot {
    calls: Vec<Vec<String>>,
}

#[cfg(test)]
struct SeamGuard;

#[cfg(test)]
impl Drop for SeamGuard {
    fn drop(&mut self) {
        SUPERVISOR_SEAM.with(|slot| *slot.borrow_mut() = None);
    }
}

#[cfg(test)]
thread_local! {
    static SUPERVISOR_SEAM: std::cell::RefCell<Option<SeamState>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn install_seam(state: SeamState) -> SeamGuard {
    SUPERVISOR_SEAM.with(|slot| *slot.borrow_mut() = Some(state));
    SeamGuard
}

#[cfg(test)]
fn seam_host() -> Option<SupervisorHost> {
    SUPERVISOR_SEAM.with(|slot| slot.borrow().as_ref().map(|state| state.host))
}

#[cfg(test)]
fn seam_snapshot() -> Option<SeamSnapshot> {
    SUPERVISOR_SEAM.with(|slot| {
        slot.borrow().as_ref().map(|state| SeamSnapshot {
            calls: state.calls.clone(),
        })
    })
}

#[cfg(test)]
fn seam_run_tool(program: &str, args: &[&str]) -> Result<ToolResult> {
    SUPERVISOR_SEAM.with(|slot| {
        let mut guard = slot.borrow_mut();
        let seam = guard
            .as_mut()
            .context("refusing to spawn a supervisor tool without the test seam")?;
        seam.calls.push(
            std::iter::once(program.to_string())
                .chain(args.iter().copied().map(str::to_string))
                .collect(),
        );
        if seam.spawn_error {
            bail!("supervisor tool failed to spawn");
        }
        if program == "launchctl" && args.first() == Some(&"bootout") {
            return Ok(ToolResult {
                code: Some(0),
                stderr: String::new(),
            });
        }
        if program == "launchctl" && args.first() == Some(&"bootstrap") {
            if seam.fail_bootstrap {
                return Ok(ToolResult {
                    code: Some(1),
                    stderr: "bootstrap failed".to_string(),
                });
            }
            return Ok(ToolResult {
                code: Some(0),
                stderr: String::new(),
            });
        }
        if program == "systemctl" && args.contains(&"daemon-reload") {
            return Ok(ToolResult {
                code: Some(0),
                stderr: String::new(),
            });
        }
        if program == "systemctl" && args.contains(&"enable") {
            if seam.fail_bootstrap {
                return Ok(ToolResult {
                    code: Some(1),
                    stderr: "enable failed".to_string(),
                });
            }
            if !seam.omit_wants_symlink {
                if let (Some(dir), Some(unit)) = (seam.unit_dir.clone(), args.last().copied()) {
                    let wants = dir.join("timers.target.wants");
                    let _ = fs::create_dir_all(&wants);
                    let link = wants.join(unit);
                    let _ = fs::remove_file(&link);
                    // Only the cfg(unix) systemd tests read the link.
                    #[cfg(unix)]
                    let _ = std::os::unix::fs::symlink(dir.join(unit), &link);
                }
            }
            return Ok(ToolResult {
                code: Some(0),
                stderr: String::new(),
            });
        }
        if program == "systemctl" && args.contains(&"disable") {
            if let Some(dir) = seam.unit_dir.clone() {
                if let Some(unit) = args.last().copied() {
                    let _ = fs::remove_file(dir.join("timers.target.wants").join(unit));
                }
            }
            return Ok(ToolResult {
                code: Some(0),
                stderr: String::new(),
            });
        }
        bail!("unexpected supervisor tool: {program} {}", args.join(" "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop_policy() -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "scope": "desktop",
            "include_bots": false,
            "interval_secs": 60,
            "providers": ENROLLABLE_PROVIDERS,
            "explicit_roots": [],
            "exclude_roots": [],
            "supervisor": null,
        }))
        .unwrap()
    }

    fn copy_pi(home: &Path) -> PathBuf {
        let dest_dir = home.join(".pi/agent/sessions");
        fs::create_dir_all(&dest_dir).unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/pi/session.jsonl");
        fs::copy(&src, dest_dir.join("session.jsonl")).unwrap();
        dest_dir
    }

    fn commit_args() -> EnrollArgs {
        EnrollArgs {
            mode: EnrollMode::Commit {
                no_supervisor: true,
            },
            ..EnrollArgs::default()
        }
    }

    #[test]
    fn preview_lists_paths_and_no_fixture_bytes() {
        let path = PathBuf::from("/tmp/work/notes");
        let roots = MachineRoots {
            enroll: vec![MachineRoot {
                provider: "tracked".to_string(),
                path: path.clone(),
                origin: RootOrigin::AlreadyTracked,
                class: "operator",
            }],
            skipped_missing: vec![],
            refused: vec![],
        };
        let vault = PathBuf::from("/tmp/vault");
        let intervals = std::collections::BTreeMap::new();
        let view = PreviewView {
            vault: &vault,
            include_bots: false,
            interval_secs: 60,
            provider_intervals: &intervals,
            label: "com.trace-vault.sync.0123abcd".to_string(),
            label_provisional: false,
            vault_will_be_created: false,
            roots: &roots,
        };
        let text = preview_human(&view);
        let line = text
            .lines()
            .find(|line| line.contains("notes"))
            .expect("tracked path line");
        assert!(line.contains("tracked"), "{line}");
        assert!(line.contains("operator"), "{line}");
        assert!(line.contains("already-tracked"), "{line}");
        assert!(!line.contains("GA"), "{line}");
        assert!(!line.contains("dsh"), "{line}");
        let fixture = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/providers/pi/session.jsonl"),
        )
        .unwrap();
        assert!(!text.contains(fixture.lines().next().unwrap()));
        assert!(text.contains("supervisor: null"));
        assert!(text.contains("label: com.trace-vault.sync.0123abcd"));
        assert!(!text.contains("label is provisional"));
        assert!(text.contains("no session contents read"));

        let value = preview_value(&view);
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["include_bots"], false);
        assert_eq!(value["interval_secs"], 60);
        assert_eq!(value["label"], "com.trace-vault.sync.0123abcd");
        assert_eq!(value["label_provisional"], false);
        assert_eq!(value["enroll"][0]["provider"], "tracked");
        assert_eq!(value["enroll"][0]["class"], "operator");
        assert_eq!(value["enroll"][0]["origin"], "already-tracked");
        assert_eq!(value["enroll"][0]["path"], "/tmp/work/notes");
        assert!(value.get("skipped_missing").unwrap().is_array());
        assert!(value.get("refused").unwrap().is_array());
        assert!(!value.to_string().contains("hello fixture"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_home_root_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let link = home.path().join("link-home");
        std::os::unix::fs::symlink(home.path(), &link).unwrap();
        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![link],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("home directory"), "{}", err);

        let home_slash = PathBuf::from(format!("{}/", home.path().display()));
        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![home_slash],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("home directory"), "{}", err);

        let nested = home.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![nested.join("..")],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("home directory"), "{}", err);

        let to_root = home.path().join("to-root");
        std::os::unix::fs::symlink("/", &to_root).unwrap();
        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![to_root],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("filesystem root"), "{}", err);

        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![PathBuf::from("/usr/..")],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("filesystem root"), "{}", err);

        let missing = home.path().join("does-not-exist");
        let err = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                roots: vec![missing],
                ..commit_args()
            },
            false,
            false,
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("does not exist"), "{text}");
        assert!(!text.contains("home directory"), "{text}");
        assert!(!text.contains("filesystem root"), "{text}");

        let notes = home.path().join("work-notes");
        fs::create_dir(&notes).unwrap();
        let code = command_enroll(
            home.path(),
            vault.path(),
            &EnrollArgs {
                mode: EnrollMode::Preview,
                roots: vec![notes],
                ..EnrollArgs::default()
            },
            false,
            false,
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(!vault.path().join("enrollment.json").exists());
        assert!(!vault.path().join("vault.sqlite3").exists());
        assert!(!vault.path().join("vault.lock").exists());
    }

    #[test]
    fn corrupt_enrollment_is_an_error_and_has_no_roots() {
        let home = tempfile::tempdir().unwrap();
        copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        let path = enrollment_path(vault.path());
        let cases = [
            "{not json".to_string(),
            r#"{"version":1,"scope":"desktop","include_bots":false,"interval_secs":60,"providers":["pi"],"explicit_roots":[],"exclude_roots":[]}"#.to_string(),
            serde_json::json!({
                "version": 2,
                "scope": "desktop",
                "include_bots": false,
                "interval_secs": 60,
                "providers": ["pi"],
                "explicit_roots": [],
                "exclude_roots": [],
                "supervisor": null,
            })
            .to_string(),
            serde_json::json!({
                "version": 1,
                "scope": "desktop",
                "include_bots": false,
                "interval_secs": 60,
                "providers": ["not-a-harness"],
                "explicit_roots": [],
                "exclude_roots": [],
                "supervisor": null,
            })
            .to_string(),
        ];
        for (index, body) in cases.iter().enumerate() {
            fs::write(&path, body).unwrap();
            let err = command_sync_enrolled(
                home.path(),
                vault.path(),
                &SyncArgs {
                    only_roots: vec![],
                    batch_size: 64,
                    lock_timeout: DEFAULT_LOCK_TIMEOUT,
                },
            )
            .unwrap_err();
            let text = err.to_string();
            assert!(
                text.contains("corrupt")
                    || text.contains("supervisor")
                    || text.contains("unsupported")
                    || text.contains("outside"),
                "case {index}: {text}"
            );
            assert!(
                !vault.path().join("vault.sqlite3").exists(),
                "case {index} scanned: {text}"
            );
            assert!(
                !vault.path().join("vault.lock").exists(),
                "case {index} took the lock"
            );
        }
        let show = command_show(
            home.path(),
            vault.path(),
            false,
            false,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap_err();
        assert!(
            !vault.path().join("vault.sqlite3").exists(),
            "show scanned: {show}"
        );
    }

    #[test]
    fn supervisor_null_is_not_corrupt() {
        let home = tempfile::tempdir().unwrap();
        copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        let code = command_enroll(home.path(), vault.path(), &commit_args(), false, false).unwrap();
        assert_eq!(code, 0);
        let path = enrollment_path(vault.path());
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(value.get("supervisor").is_some());
        assert!(value["supervisor"].is_null());
        assert_eq!(value["bootstrap"], "complete");
        assert_eq!(value["version"], 1);
        assert_eq!(value["scope"], "desktop");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        let opened = Vault::open(vault.path()).unwrap();
        assert!(opened.known_roots().unwrap().is_empty());
        drop(opened);
        assert!(vault.path().join("vault.sqlite3").exists());
        assert!(vault.path().join("blobs").exists());
        assert!(vault.path().join("supervisor.log").is_file());
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);
        assert!(!path.exists());
        assert!(vault.path().join("vault.sqlite3").exists());
        assert!(vault.path().join("blobs").exists());
        assert!(!vault.path().join("supervisor.log").exists());
        assert!(!vault.path().join("supervisor.log.1").exists());
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);

        let vault = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(vault.path()), desktop_policy()).unwrap();
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(enrollment_path(vault.path()).exists());
    }

    #[test]
    fn sync_enrolled_root_narrows_and_does_not_record() {
        let home = tempfile::tempdir().unwrap();
        let pi = copy_pi(home.path());
        let sessions = home.path().join("notes/sessions");
        fs::create_dir_all(&sessions).unwrap();
        let native = sessions.join("session.jsonl");
        fs::write(&native, "{\"content\":\"should-not-ingest\"}\n").unwrap();
        let before = fs::read(&native).unwrap();

        let refused = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(refused.path()), desktop_policy()).unwrap();
        let err = command_sync_enrolled(
            home.path(),
            refused.path(),
            &SyncArgs {
                only_roots: vec![sessions.clone()],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("not an enrolled path"), "{}", err);
        assert!(!refused.path().join("vault.sqlite3").exists());
        assert_eq!(fs::read(&native).unwrap(), before);

        let vault = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(vault.path()), desktop_policy()).unwrap();
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![pi],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        let opened = Vault::open(vault.path()).unwrap();
        assert!(
            opened.known_roots().unwrap().is_empty(),
            "enrolled root was recorded"
        );
        let roots: String = opened
            .conn()
            .query_row("SELECT roots_json FROM installations", [], |row| row.get(0))
            .unwrap();
        assert_eq!(roots, "[]");
        let raw: i64 = opened
            .conn()
            .query_row("SELECT COUNT(*) FROM raw_records", [], |row| row.get(0))
            .unwrap();
        assert!(raw > 0, "enrolled pi root did not commit");
        drop(opened);
        assert_eq!(fs::read(&native).unwrap(), before);
    }

    fn commit_with_supervisor() -> EnrollArgs {
        EnrollArgs {
            mode: EnrollMode::Commit {
                no_supervisor: false,
            },
            ..EnrollArgs::default()
        }
    }

    fn seam_ok(host: SupervisorHost, unit_dir: Option<PathBuf>) -> SeamState {
        SeamState {
            host,
            fail_bootstrap: false,
            spawn_error: false,
            omit_wants_symlink: false,
            unit_dir,
            calls: Vec::new(),
        }
    }

    fn assert_dir_empty(dir: &Path) {
        if !dir.exists() {
            return;
        }
        let left: Vec<_> = fs::read_dir(dir).unwrap().collect();
        assert!(left.is_empty(), "{} not empty: {left:?}", dir.display());
    }

    fn calls_text(calls: &[Vec<String>]) -> String {
        calls
            .iter()
            .map(|call| call.join(" "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn failed_bootstrap_does_not_exit_0() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let _guard = install_seam(SeamState {
            fail_bootstrap: true,
            ..seam_ok(SupervisorHost::Launchd, None)
        });
        let code = command_enroll(
            &home_canon,
            vault.path(),
            &commit_with_supervisor(),
            false,
            false,
        )
        .unwrap();
        assert_eq!(code, 1);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
        assert!(value["supervisor"].is_null(), "{value}");
        assert!(value.get("unit_path").is_none());
        let snap = seam_snapshot().unwrap();
        let rendered = calls_text(&snap.calls);
        let boot_at = rendered
            .rfind("launchctl bootout")
            .expect("rollback bootout");
        let strap_at = rendered
            .rfind("launchctl bootstrap")
            .expect("bootstrap attempt");
        assert!(boot_at > strap_at, "{rendered}");
        let agents = launch_agents_dir(&home_canon);
        if agents.exists() {
            let left: Vec<_> = fs::read_dir(&agents).unwrap().collect();
            assert!(left.is_empty(), "plist left behind: {left:?}");
        }
    }

    #[test]
    fn tool_spawn_error_after_unit_file_rolls_back() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        {
            let _guard = install_seam(SeamState {
                spawn_error: true,
                ..seam_ok(SupervisorHost::Launchd, None)
            });
            let code = command_enroll(
                &home_canon,
                vault.path(),
                &commit_with_supervisor(),
                false,
                false,
            )
            .unwrap();
            assert_eq!(code, 1);
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
            assert!(value["supervisor"].is_null(), "{value}");
            assert_dir_empty(&launch_agents_dir(&home_canon));
            let rendered = calls_text(&seam_snapshot().unwrap().calls);
            assert!(rendered.contains("launchctl bootstrap"), "{rendered}");
            let boot_at = rendered
                .rfind("launchctl bootout")
                .expect("rollback bootout");
            let strap_at = rendered
                .rfind("launchctl bootstrap")
                .expect("bootstrap attempt");
            assert!(boot_at > strap_at, "{rendered}");
        }
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let session = home_canon.join(".dsh/sessions/proj/sess");
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("session.jsonl.zstd"), b"not-a-zstd-frame").unwrap();
        let unit_dir = systemd_user_dir(&home_canon);
        let _guard = install_seam(SeamState {
            spawn_error: true,
            ..seam_ok(SupervisorHost::Systemd, Some(unit_dir.clone()))
        });
        let code = command_enroll(
            &home_canon,
            vault.path(),
            &commit_with_supervisor(),
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            code, 2,
            "ingest error must not be hidden by the spawn failure"
        );
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
        assert!(value["supervisor"].is_null(), "{value}");
        assert_dir_empty(&unit_dir);
        let rendered = calls_text(&seam_snapshot().unwrap().calls);
        assert!(rendered.contains("daemon-reload"), "{rendered}");
        assert!(rendered.contains("disable"), "{rendered}");
        assert!(!rendered.contains(" start "), "{rendered}");
    }

    #[test]
    fn launchd_plist_is_oneshot_without_keepalive() {
        let plist = render_launchd_plist(
            "com.trace-vault.sync.0123abcd",
            "/opt/trace-vault",
            "/vaults/demo",
            60,
        );
        assert!(plist.contains("<key>StartInterval</key>"), "{plist}");
        assert!(plist.contains("<integer>60</integer>"), "{plist}");
        assert!(
            plist.contains("<key>RunAtLoad</key>\n\t<false/>"),
            "{plist}"
        );
        assert!(!plist.contains("<true/>"), "{plist}");
        assert!(!plist.contains("KeepAlive"), "{plist}");
        assert!(!plist.contains("StandardOutPath"), "{plist}");
        assert!(!plist.contains("StandardErrorPath"), "{plist}");
        assert!(!plist.contains("supervisor.log"), "{plist}");
        let sync_at = plist.rfind("<string>sync</string>").expect("sync argv");
        let enrolled_at = plist
            .rfind("<string>--enrolled</string>")
            .expect("enrolled argv");
        assert!(enrolled_at > sync_at, "{plist}");
        assert!(
            !plist[enrolled_at + "<string>--enrolled</string>".len()..].contains("<string>"),
            "{plist}"
        );
        assert!(
            plist.contains("<string>/opt/trace-vault</string>"),
            "{plist}"
        );
        assert!(plist.contains("<string>--vault</string>"), "{plist}");
        assert!(plist.contains("<string>/vaults/demo</string>"), "{plist}");
    }

    #[cfg(unix)]
    #[test]
    fn linux_timer_fires_without_a_prior_service_start() {
        let service = render_systemd_service("/opt/trace-vault", "/vaults/demo");
        assert!(service.contains("Type=oneshot"), "{service}");
        assert!(!service.contains("Restart=always"), "{service}");
        assert!(!service.contains("[Install]"), "{service}");
        assert!(!service.contains("StandardOutput"), "{service}");
        assert!(!service.contains("StandardError"), "{service}");
        assert!(!service.contains("supervisor.log"), "{service}");
        assert!(service.contains("sync"), "{service}");
        assert!(service.contains("--enrolled"), "{service}");

        let timer = render_systemd_timer(60);
        assert!(timer.contains("OnActiveSec="), "{timer}");
        assert!(timer.contains("OnUnitActiveSec="), "{timer}");
        assert!(timer.contains("AccuracySec=1s"), "{timer}");
        assert!(timer.contains("Persistent=false"), "{timer}");
        assert!(timer.contains("[Install]"), "{timer}");
        assert!(timer.contains("WantedBy=timers.target"), "{timer}");
        assert!(!timer.contains("Unit="), "{timer}");

        let probe = tempfile::tempdir().unwrap();
        let label = "trace-vault-sync-0123abcd";
        assert!(!systemd_timer_wants_link(probe.path(), label));
        let wants = probe.path().join("timers.target.wants");
        fs::create_dir_all(&wants).unwrap();
        std::os::unix::fs::symlink(
            probe.path().join(format!("{label}.timer")),
            wants.join(format!("{label}.timer")),
        )
        .unwrap();
        assert!(systemd_timer_wants_link(probe.path(), label));

        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let unit_dir = systemd_user_dir(&home_canon);
        {
            let _guard = install_seam(SeamState {
                omit_wants_symlink: true,
                ..seam_ok(SupervisorHost::Systemd, Some(unit_dir.clone()))
            });
            let code = command_enroll(
                &home_canon,
                vault.path(),
                &commit_with_supervisor(),
                false,
                false,
            )
            .unwrap();
            assert_eq!(code, 1);
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
            assert!(value["supervisor"].is_null(), "{value}");
            let snap = seam_snapshot().unwrap();
            assert!(snap.calls.iter().any(|call| {
                call.iter().any(|arg| arg == "enable")
                    && call.iter().any(|arg| arg.ends_with(".timer"))
            }));
            assert!(snap.calls.iter().any(|call| {
                call.iter().any(|arg| arg == "disable")
                    && call.iter().any(|arg| arg.ends_with(".timer"))
            }));
            assert!(!snap.calls.iter().any(|call| {
                call.iter().any(|arg| arg == "enable")
                    && call.iter().any(|arg| arg.ends_with(".service"))
            }));
            assert!(!snap
                .calls
                .iter()
                .any(|call| call.iter().any(|arg| arg == "start")));
            assert!(
                !unit_dir.join("timers.target.wants").exists() || {
                    fs::read_dir(unit_dir.join("timers.target.wants"))
                        .map(|dir| dir.count() == 0)
                        .unwrap_or(true)
                }
            );
        }
        {
            let _guard = install_seam(seam_ok(SupervisorHost::Systemd, Some(unit_dir.clone())));
            let code = command_enroll(
                &home_canon,
                vault.path(),
                &commit_with_supervisor(),
                false,
                false,
            )
            .unwrap();
            assert_eq!(code, 0);
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
            assert_eq!(value["supervisor"]["kind"], "systemd");
            let unit_path = value["supervisor"]["unit_path"].as_str().unwrap();
            assert!(unit_path.ends_with(".timer"), "{unit_path}");
            assert!(Path::new(unit_path).starts_with(&home_canon), "{unit_path}");
            let label = value["supervisor"]["label"].as_str().unwrap();
            assert!(systemd_timer_wants_link(&unit_dir, label));
            let service =
                fs::read_to_string(Path::new(unit_path).with_extension("service")).unwrap();
            assert!(service.contains("Type=oneshot"), "{service}");
            assert!(!service.contains("[Install]"), "{service}");
            assert!(!service.contains("Restart=always"), "{service}");
            let timer = fs::read_to_string(unit_path).unwrap();
            assert!(timer.contains("WantedBy=timers.target"), "{timer}");
            assert!(timer.contains("OnActiveSec="), "{timer}");
            assert!(timer.contains("AccuracySec=1s"), "{timer}");
            assert!(timer.contains("Persistent=false"), "{timer}");
            let snap = seam_snapshot().unwrap();
            assert!(!snap.calls.iter().any(|call| {
                call.iter().any(|arg| arg == "enable")
                    && call.iter().any(|arg| arg.ends_with(".service"))
            }));
        }
    }

    #[test]
    fn windows_plan_installs_no_unit() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let _guard = install_seam(seam_ok(SupervisorHost::Windows, None));
        let code = command_enroll(
            &home_canon,
            vault.path(),
            &commit_with_supervisor(),
            false,
            false,
        )
        .unwrap();
        assert_eq!(code, 0);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
        assert!(value["supervisor"].is_null(), "{value}");
        assert!(value["supervisor"].get("unit_path").is_none());
        assert!(value.get("unit_path").is_none());
        let note = windows_schedule_note(value["interval_secs"].as_u64().unwrap());
        assert!(note.contains("trace-vault sync --enrolled"), "{note}");
        assert!(note.contains("Task Scheduler"), "{note}");
        assert!(note.contains("oneshot"), "{note}");
        assert!(note.contains(&value["interval_secs"].to_string()), "{note}");
        assert!(note.to_lowercase().contains("overlap"), "{note}");
        let binary = value["binary"].as_str().unwrap();
        assert!(Path::new(binary).is_absolute(), "{binary}");
        assert!(seam_snapshot().unwrap().calls.is_empty());
        assert!(!launch_agents_dir(&home_canon).exists());
        assert!(!systemd_user_dir(&home_canon).exists());
    }

    #[cfg(unix)]
    #[test]
    fn commit_records_launchd_supervisor_after_bootstrap() {
        let home = tempfile::tempdir().unwrap();
        let real = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let link = home_canon.join("vault-link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();
        let _guard = install_seam(seam_ok(SupervisorHost::Launchd, None));
        let code =
            command_enroll(&home_canon, &link, &commit_with_supervisor(), false, false).unwrap();
        assert_eq!(code, 0);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(&link)).unwrap()).unwrap();
        assert_eq!(value["supervisor"]["kind"], "launchd");
        let label = value["supervisor"]["label"].as_str().unwrap();
        assert!(label.starts_with("com.trace-vault.sync."), "{label}");
        assert_eq!(label.len(), "com.trace-vault.sync.".len() + 8);
        let (identity, provisional) = supervisor_identity_path(real.path()).unwrap();
        assert!(!provisional);
        assert_eq!(
            supervisor_identity_path(&link).unwrap().0,
            identity,
            "symlink vault and target must share one label"
        );
        assert!(label.ends_with(&label_suffix(&identity).unwrap()));
        let unit_path = PathBuf::from(value["supervisor"]["unit_path"].as_str().unwrap());
        assert!(
            unit_path.starts_with(&home_canon),
            "{}",
            unit_path.display()
        );
        let plist_name = format!("{label}.plist");
        assert_eq!(
            unit_path.file_name().and_then(|name| name.to_str()),
            Some(plist_name.as_str())
        );
        let plist = fs::read_to_string(&unit_path).unwrap();
        assert!(plist.contains("<key>StartInterval</key>"), "{plist}");
        assert!(
            plist.contains("<key>RunAtLoad</key>\n\t<false/>"),
            "{plist}"
        );
        assert!(!plist.contains("KeepAlive"), "{plist}");
        assert!(!plist.contains("supervisor.log"), "{plist}");
        assert!(plist.contains("--enrolled"), "{plist}");
        let snap = seam_snapshot().unwrap();
        let joined: Vec<String> = snap.calls.iter().map(|call| call.join(" ")).collect();
        let last_boot = joined
            .iter()
            .rposition(|line| line.contains("bootout"))
            .unwrap();
        let last_strap = joined
            .iter()
            .rposition(|line| line.contains("bootstrap"))
            .unwrap();
        assert!(last_strap > last_boot, "{joined:?}");
        let binary = value["binary"].as_str().unwrap();
        assert!(Path::new(binary).is_absolute(), "{binary}");
        assert!(plist.contains(&xml_escape(binary)), "{plist}");
    }

    #[test]
    fn missing_vault_label_is_provisional_and_lexical() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("a/../b/./vault");
        let (path, provisional) = supervisor_identity_path(&missing).unwrap();
        assert!(provisional);
        assert_eq!(path, root.path().join("b/vault"));
        assert!(!missing.exists());
        let suffix = label_suffix(&path).unwrap();
        assert_eq!(suffix.len(), 8);
        assert!(suffix
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn supervisor_log_rotates_by_rename() {
        let vault = tempfile::tempdir().unwrap();
        append_supervisor_log(
            vault.path(),
            "event=ingest provider=pi path=/x inserted=0 previously_seen=0 failed=false error_class=none\n",
        )
        .unwrap();
        assert!(!vault.path().join("supervisor.log.1").exists());
        let old = vec![b'x'; (SUPERVISOR_LOG_LIMIT as usize) - 8];
        let path = vault.path().join("supervisor.log");
        fs::write(&path, &old).unwrap();
        let mut held = fs::File::open(&path).unwrap();
        let line = "event=ingest provider=pi path=/tmp/pi inserted=1 previously_seen=0 failed=false error_class=none\n";
        append_supervisor_log(vault.path(), line).unwrap();
        assert_eq!(
            fs::read(vault.path().join("supervisor.log.1")).unwrap(),
            old
        );
        assert_eq!(fs::read(&path).unwrap(), line.as_bytes());
        use std::io::{Read, Seek, SeekFrom};
        held.seek(SeekFrom::Start(0)).unwrap();
        let mut buf = Vec::new();
        held.read_to_end(&mut buf).unwrap();
        assert_eq!(buf, old);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn enrolled_pass_appends_supervisor_log_without_rewriting_policy() {
        let home = tempfile::tempdir().unwrap();
        copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        let policy = desktop_policy();
        fs::write(enrollment_path(vault.path()), &policy).unwrap();
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            fs::read(enrollment_path(vault.path())).unwrap(),
            policy.as_bytes()
        );
        let log = fs::read_to_string(vault.path().join("supervisor.log")).unwrap();
        assert!(log.contains("event=ingest"), "{log}");
        assert!(log.contains("provider=pi"), "{log}");
        assert!(log.contains("previously_seen="), "{log}");
        assert!(log.contains("included="), "{log}");
        assert!(log.contains("error_class=none"), "{log}");
        assert!(!log.contains("payload_json"), "{log}");
        assert!(!log.contains("hello fixture"), "{log}");
        assert_eq!(log.lines().count(), 1, "{log}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(vault.path().join("supervisor.log"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    fn provider_policy(providers: &[&str], include_bots: bool) -> Vec<u8> {
        serde_json::to_vec_pretty(&serde_json::json!({
            "version": 1,
            "scope": "desktop",
            "include_bots": include_bots,
            "interval_secs": 60,
            "providers": providers,
            "explicit_roots": [],
            "exclude_roots": [],
            "supervisor": null,
        }))
        .unwrap()
    }

    fn sync_enrolled(home: &Path, vault: &Path) -> (i32, String) {
        let code = command_sync_enrolled(
            home,
            vault,
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        let log = fs::read_to_string(vault.join("supervisor.log")).unwrap_or_default();
        (code, log)
    }

    #[test]
    fn enrolled_grok_sessions_root_ingests_events() {
        let home = tempfile::tempdir().unwrap();
        let dest = home.path().join(".grok/sessions/cwd/sess");
        fs::create_dir_all(&dest).unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/grok/events.jsonl");
        fs::copy(&src, dest.join("events.jsonl")).unwrap();
        let vault = tempfile::tempdir().unwrap();
        fs::write(
            enrollment_path(vault.path()),
            provider_policy(&["grok"], false),
        )
        .unwrap();
        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("provider=grok"), "{log}");
        assert!(log.contains("failed=false"), "{log}");
        assert!(log.contains("included=1"), "{log}");
        assert!(!log.contains("inserted=0"), "{log}");
        assert!(!log.contains("not a dsh session generation"), "{log}");
        let opened = tv_store::Vault::open(vault.path()).unwrap();
        let sessions = opened.list_sessions(20).unwrap();
        assert!(
            sessions.iter().any(|session| session.provider == "grok"),
            "{sessions:?}"
        );
    }

    #[test]
    fn enrolled_skipped_only_root_exits_2_and_an_empty_root_exits_0() {
        let home = tempfile::tempdir().unwrap();
        let dest = home.path().join(".grok/sessions/cwd/sess");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("events.jsonl.gz"), b"nope").unwrap();
        let vault = tempfile::tempdir().unwrap();
        fs::write(
            enrollment_path(vault.path()),
            provider_policy(&["grok"], false),
        )
        .unwrap();
        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 2, "{log}");
        assert!(log.contains("included=0"), "{log}");
        assert!(log.contains("skipped=1"), "{log}");
        assert!(log.contains("failed=true"), "{log}");
        assert!(log.contains("error_class=skipped"), "{log}");

        let empty_home = tempfile::tempdir().unwrap();
        fs::create_dir_all(empty_home.path().join(".grok/sessions")).unwrap();
        let empty_vault = tempfile::tempdir().unwrap();
        fs::write(
            enrollment_path(empty_vault.path()),
            provider_policy(&["grok"], false),
        )
        .unwrap();
        let (code, log) = sync_enrolled(empty_home.path(), empty_vault.path());
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("included=0"), "{log}");
        assert!(log.contains("skipped=0"), "{log}");
        assert!(log.contains("failed=false"), "{log}");
    }

    #[test]
    fn enrolled_dsh_bot_home_ingests_sessions() {
        if std::env::var_os("HARNESS_RELAY_BOTS_DIR").is_some() {
            // Reading that directory would leave the temp home's profile unseen.
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let dsh_home = home.path().join("var/dsh-home");
        let log_path = dsh_home.join("sessions/proj/s/session.v3.jsonl");
        fs::create_dir_all(log_path.parent().unwrap()).unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/dsh/sess-dsh-1/session.v3.jsonl");
        fs::copy(&src, &log_path).unwrap();
        let bots = home.path().join(".harness-relay/bots");
        fs::create_dir_all(&bots).unwrap();
        fs::write(
            bots.join("dsh.toml"),
            format!("[dsh]\nhome = \"{}\"\n", dsh_home.display()),
        )
        .unwrap();
        let vault = tempfile::tempdir().unwrap();
        fs::write(
            enrollment_path(vault.path()),
            provider_policy(&["dsh"], true),
        )
        .unwrap();
        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("provider=dsh"), "{log}");
        assert!(log.contains("failed=false"), "{log}");
        assert!(!log.contains("inserted=0"), "{log}");
    }

    #[test]
    fn unenroll_bootouts_recorded_unit_and_keeps_evidence() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let opened = tv_store::Vault::init(vault.path()).unwrap();
        drop(opened);
        fs::create_dir_all(vault.path().join("blobs")).unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let label = "com.trace-vault.sync.abcdef01";
        let plist = launch_agents_dir(&home_canon).join(format!("{label}.plist"));
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        fs::write(&plist, b"plist").unwrap();
        let body = serde_json::json!({
            "version": 1,
            "scope": "desktop",
            "include_bots": false,
            "interval_secs": 60,
            "providers": ["pi"],
            "explicit_roots": [],
            "exclude_roots": [],
            "supervisor": {
                "kind": "launchd",
                "label": label,
                "unit_path": plist,
            }
        });
        fs::write(
            enrollment_path(vault.path()),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
        fs::write(vault.path().join("supervisor.log"), b"old\n").unwrap();
        fs::write(vault.path().join("supervisor.log.1"), b"older\n").unwrap();
        let sqlite = fs::read(vault.path().join("vault.sqlite3")).unwrap();
        let _guard = install_seam(seam_ok(SupervisorHost::Launchd, None));
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);
        assert!(!enrollment_path(vault.path()).exists());
        assert!(!plist.exists());
        assert!(!vault.path().join("supervisor.log").exists());
        assert!(!vault.path().join("supervisor.log.1").exists());
        assert_eq!(
            fs::read(vault.path().join("vault.sqlite3")).unwrap(),
            sqlite
        );
        assert!(vault.path().join("blobs").exists());
        let snap = seam_snapshot().unwrap();
        assert!(snap
            .calls
            .iter()
            .any(|call| call.iter().any(|arg| arg == "bootout")));
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);
    }

    #[test]
    fn missing_unit_text_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let unit = dir.path().join("com.trace-vault.sync.abcdef01.plist");
        fs::write(&unit, b"x").unwrap();
        assert!(missing_unit("Boot-out failed: 3: No such process", &unit));
        assert!(!missing_unit("permission denied", &unit));
    }

    #[test]
    fn failed_pass_leaves_bootstrap_in_progress() {
        let home = tempfile::tempdir().unwrap();
        let home_canon = home.path().canonicalize().unwrap();
        let session = home_canon.join(".dsh/sessions/proj/sess");
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("session.jsonl.zstd"), b"not-a-zstd-frame").unwrap();
        let vault = tempfile::tempdir().unwrap();
        let code = command_enroll(&home_canon, vault.path(), &commit_args(), false, false).unwrap();
        assert_eq!(code, 2);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
        assert_eq!(value["bootstrap"], "in_progress");
        assert!(value["supervisor"].is_null());
    }

    #[test]
    fn second_commit_keeps_committed_rows() {
        let home = tempfile::tempdir().unwrap();
        copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        assert_eq!(
            command_enroll(home.path(), vault.path(), &commit_args(), false, false).unwrap(),
            0
        );
        let opened = Vault::open(vault.path()).unwrap();
        let raw: i64 = opened
            .conn()
            .query_row("SELECT COUNT(*) FROM raw_records", [], |row| row.get(0))
            .unwrap();
        let position: String = opened
            .conn()
            .query_row("SELECT position FROM source_cursors", [], |row| row.get(0))
            .unwrap();
        drop(opened);
        assert!(raw > 0);
        assert_eq!(
            command_enroll(home.path(), vault.path(), &commit_args(), false, false).unwrap(),
            0
        );
        let opened = Vault::open(vault.path()).unwrap();
        let again: i64 = opened
            .conn()
            .query_row("SELECT COUNT(*) FROM raw_records", [], |row| row.get(0))
            .unwrap();
        let position_again: String = opened
            .conn()
            .query_row("SELECT position FROM source_cursors", [], |row| row.get(0))
            .unwrap();
        drop(opened);
        assert_eq!(again, raw);
        assert_eq!(position_again, position);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault.path())).unwrap()).unwrap();
        assert_eq!(value["bootstrap"], "complete");
    }

    #[test]
    fn missing_bootstrap_field_is_complete() {
        let vault = tempfile::tempdir().unwrap();
        let path = enrollment_path(vault.path());
        fs::write(&path, desktop_policy()).unwrap();
        let loaded = load_enrollment_file(&path).unwrap().unwrap();
        assert_eq!(loaded.bootstrap, Bootstrap::Complete);
        assert!(loaded.provider_intervals.is_empty());
        let on_disk = fs::read_to_string(&path).unwrap();
        assert!(!on_disk.contains("bootstrap"), "{on_disk}");
    }

    #[test]
    fn provider_interval_skip_does_not_open_the_vault() {
        let home = tempfile::tempdir().unwrap();
        copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        let policy = serde_json::json!({
            "version": 1,
            "scope": "desktop",
            "include_bots": false,
            "interval_secs": 60,
            "providers": ["pi"],
            "explicit_roots": [],
            "exclude_roots": [],
            "supervisor": null,
            "bootstrap": "complete",
            "provider_intervals": {"pi": 3600},
        });
        fs::write(
            enrollment_path(vault.path()),
            serde_json::to_vec_pretty(&policy).unwrap(),
        )
        .unwrap();
        let now = tv_domain::time::now_utc().timestamp();
        fs::write(attempts_path(vault.path()), format!("{{\"pi\":{now}}}\n")).unwrap();
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(!vault.path().join("vault.sqlite3").exists());
        assert!(!vault.path().join("vault.lock").exists());
    }

    #[test]
    fn provider_interval_below_minimum_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let notes = home.path().join("notes");
        fs::create_dir(&notes).unwrap();
        let err = command_enroll(
            home.path(),
            &home.path().join("vault"),
            &EnrollArgs {
                mode: EnrollMode::Preview,
                roots: vec![notes],
                provider_intervals: vec!["pi=10".to_string()],
                ..EnrollArgs::default()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("at least 15"), "{err}");
    }

    fn in_progress_policy(providers: &[&str]) -> Vec<u8> {
        let mut value: serde_json::Value =
            serde_json::from_slice(&provider_policy(providers, false)).unwrap();
        value["bootstrap"] = serde_json::json!("in_progress");
        serde_json::to_vec_pretty(&value).unwrap()
    }

    fn bootstrap_on_disk(vault: &Path) -> serde_json::Value {
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(enrollment_path(vault)).unwrap()).unwrap();
        value["bootstrap"].clone()
    }

    /// A resumed bootstrap completes on the first clean `sync --enrolled`
    /// over every root. A narrowed pass does not complete it.
    #[test]
    fn clean_sync_enrolled_completes_a_resumed_bootstrap() {
        let home = tempfile::tempdir().unwrap();
        let pi = copy_pi(home.path());
        let vault = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(vault.path()), in_progress_policy(&["pi"])).unwrap();

        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![pi],
                batch_size: 64,
                lock_timeout: DEFAULT_LOCK_TIMEOUT,
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(bootstrap_on_disk(vault.path()), "in_progress");

        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 0, "{log}");
        assert_eq!(bootstrap_on_disk(vault.path()), "complete");
    }

    #[test]
    fn failed_sync_enrolled_leaves_bootstrap_in_progress() {
        let home = tempfile::tempdir().unwrap();
        let session = home.path().join(".dsh/sessions/proj/sess");
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("session.jsonl.zstd"), b"not-a-zstd-frame").unwrap();
        let vault = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(vault.path()), in_progress_policy(&["dsh"])).unwrap();
        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 2, "{log}");
        assert_eq!(bootstrap_on_disk(vault.path()), "in_progress");
    }

    /// A bot store is read by its own provider even when its path names
    /// no provider. An OpenClaw `state_dir` is any absolute directory.
    #[test]
    fn enrolled_bot_state_dir_is_read_as_its_provider() {
        if std::env::var_os("HARNESS_RELAY_BOTS_DIR").is_some() {
            // Reading that directory would leave the temp home's profile unseen.
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let state = home.path().join("var/data/state");
        fs::create_dir_all(&state).unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/providers/openclaw/openclaw.sqlite");
        fs::copy(&src, state.join("store.sqlite")).unwrap();
        let bots = home.path().join(".harness-relay/bots");
        fs::create_dir_all(&bots).unwrap();
        fs::write(
            bots.join("claw.toml"),
            format!("[openclaw]\nstate_dir = \"{}\"\n", state.display()),
        )
        .unwrap();
        let vault = tempfile::tempdir().unwrap();
        fs::write(
            enrollment_path(vault.path()),
            provider_policy(&["openclaw"], true),
        )
        .unwrap();
        let (code, log) = sync_enrolled(home.path(), vault.path());
        assert_eq!(code, 0, "{log}");
        let opened = Vault::open(vault.path()).unwrap();
        let providers: Vec<String> = opened
            .conn()
            .prepare("SELECT DISTINCT provider FROM source_objects")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(providers, vec!["openclaw".to_string()]);
    }

    #[test]
    fn a_root_that_contains_home_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        let home = parent.path().join("home");
        fs::create_dir(&home).unwrap();
        let err = command_enroll(
            &home,
            &home.join("vault"),
            &EnrollArgs {
                mode: EnrollMode::Preview,
                roots: vec![parent.path().to_path_buf()],
                ..EnrollArgs::default()
            },
            false,
            false,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("contains the home directory"),
            "{err}"
        );
    }
}
