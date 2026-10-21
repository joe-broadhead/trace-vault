//! Opt-in machine enrollment. Policy is `$VAULT/enrollment.json`.
//!
//! This build writes `"supervisor": null` and does not install a unit, render
//! a plist, or append `supervisor.log`. A later change can install a unit
//! after the same ingest pass without recording roots.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use tv_ingest::{
    ingest, machine_roots_in, IngestConfig, MachineRoot, MachineRoots, MachineRootsOpts,
    RefusedRoot, RootOrigin, ENROLLABLE_PROVIDERS,
};
use tv_store::vault::StoreError;
use tv_store::Vault;

const JSONL_PROVIDERS: &[&str] = &["pi", "claude-code", "codex", "grok", "prime", "dsh"];
const SQLITE_PROVIDERS: &[&str] = &["opencode", "hermes", "openclaw", "goose", "pi-durable"];

pub(crate) enum EnrollMode {
    Preview,
    /// `no_supervisor` is accepted. This build never installs a unit either way.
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
        }
    }
}

pub(crate) struct SyncArgs {
    pub only_roots: Vec<PathBuf>,
    pub batch_size: usize,
}

struct Prepared {
    providers: Vec<String>,
    explicit: Vec<PathBuf>,
    exclude: Vec<PathBuf>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at: Option<String>,
}

/// `Option` would accept a missing key as `None`. This type is not `Option`,
/// so a missing `supervisor` key stays corrupt, while JSON null stays valid.
#[derive(Debug, Clone, PartialEq)]
struct Supervisor(Option<serde_json::Value>);

impl Serialize for Supervisor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(value) => value.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for Supervisor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self(if value.is_null() { None } else { Some(value) }))
    }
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
    /// Derived rebuild failed. The enrollment file has not been written.
    RebuildFailed {
        any_error: bool,
    },
}

struct PreviewView<'a> {
    vault: &'a Path,
    include_bots: bool,
    interval_secs: u64,
    label_provisional: bool,
    vault_will_be_created: bool,
    roots: &'a MachineRoots,
}

struct OneRoot {
    inserted: u64,
    failed: bool,
}

enum OpenForIngest {
    Ready(Vault),
    Locked,
    Failed(anyhow::Error),
}

pub(crate) fn current_home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .context("HOME is not set")
}

pub(crate) fn command_enroll(
    home: &Path,
    vault_dir: &Path,
    args: &EnrollArgs,
    json: bool,
    ndjson: bool,
) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    let prepared = preflight(args, &home)?;
    let policy = match read_policy(vault_dir, false)? {
        PolicyRead::Locked => {
            eprintln!("event=lock_busy");
            return Ok(1);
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
    // The directory has to exist before the label hash. This build does not
    // hash or install a unit; it still creates the directory before ingest.
    ensure_vault_dir(vault_dir)?;
    let stop = run_enrolled_pass(vault_dir, &roots.enroll, args.batch_size)?;
    let (code, write) = commit_status(stop);
    if write {
        let no_supervisor = match args.mode {
            EnrollMode::Commit { no_supervisor } => no_supervisor,
            EnrollMode::Preview => false,
        };
        let file = new_enrollment(&prepared, args, no_supervisor);
        write_enrollment_file(vault_dir, &file)?;
        let path = enrollment_path(vault_dir);
        crate::print_out(json, ndjson, &file, || {
            println!("wrote {}", path.display());
            println!("supervisor: null");
        })?;
    }
    Ok(code)
}

pub(crate) fn command_show(home: &Path, vault_dir: &Path, json: bool, ndjson: bool) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    // Lock busy wins over a missing file so a held vault.lock cannot be
    // mistaken for "not enrolled".
    let policy = match read_policy(vault_dir, true)? {
        PolicyRead::Locked => {
            eprintln!("event=lock_busy");
            return Ok(1);
        }
        other => other,
    };
    let file = match load_enrollment_file(&enrollment_path(vault_dir))? {
        Some(file) => file,
        None => bail!("not enrolled"),
    };
    validate_enrollment(&file, &home)?;
    let prepared = Prepared {
        providers: file.providers.clone(),
        explicit: file.explicit_roots.clone(),
        exclude: file.exclude_roots.clone(),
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
        println!("providers: {}", file.providers.join(" "));
        println!("explicit_roots:");
        print_path_list(&file.explicit_roots);
        println!("exclude_roots:");
        print_path_list(&file.exclude_roots);
        match &file.supervisor.0 {
            None => println!("supervisor: null"),
            Some(value) => println!("supervisor: {value}"),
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
        return Ok(0);
    }
    let text = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let file: EnrollmentFile = serde_json::from_slice(&text)
        .with_context(|| format!("enrollment file is corrupt: {}", path.display()))?;
    if file.version != 1 {
        bail!("enrollment version {} is unsupported", file.version);
    }
    // No unit was installed. Deleting the policy file is the whole unenroll,
    // including when supervisor is null. Evidence stays.
    let _ = file.supervisor;
    fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
    Ok(0)
}

pub(crate) fn command_sync_enrolled(home: &Path, vault_dir: &Path, args: &SyncArgs) -> Result<i32> {
    let home = canonical_existing(home).unwrap_or_else(|_| home.to_path_buf());
    let path = enrollment_path(vault_dir);
    let Some(file) = load_enrollment_file(&path)? else {
        println!("not enrolled");
        return Ok(0);
    };
    validate_enrollment(&file, &home)?;
    let policy = match read_policy(vault_dir, false)? {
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
    };
    let roots = resolve_roots(&home, &prepared, file.include_bots, &policy);
    let ordered = if args.only_roots.is_empty() {
        ordered_enroll(&roots.enroll)
    } else {
        narrow_enrolled(&roots.enroll, &args.only_roots)?
    };
    eprint_paths(&ordered);
    let stop = run_enrolled_pass(vault_dir, &ordered, args.batch_size)?;
    Ok(sync_status(stop))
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
    })
}

/// Missing paths fail before canonicalize. A symlink, a trailing slash, or
/// `..` that lands on the home directory or `/` is the same refusal.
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
    if let Ok(home) = home.canonicalize() {
        if canon == home {
            bail!(
                "--root is the home directory and is refused: {}",
                path.display()
            );
        }
    }
    if let Ok(fs_root) = Path::new("/").canonicalize() {
        if canon == fs_root {
            bail!(
                "--root is the filesystem root and is refused: {}",
                path.display()
            );
        }
    }
    Ok(canon)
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
    for root in &file.explicit_roots {
        if root_is_home_or_fs(root, home)? {
            bail!(
                "enrollment explicit root is the home directory or filesystem root and is refused: {}",
                root.display()
            );
        }
    }
    Ok(())
}

fn root_is_home_or_fs(path: &Path, home: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let canon = path
        .canonicalize()
        .with_context(|| format!("canonicalize {}", path.display()))?;
    if let Ok(home) = home.canonicalize() {
        if canon == home {
            return Ok(true);
        }
    }
    if let Ok(fs_root) = Path::new("/").canonicalize() {
        if canon == fs_root {
            return Ok(true);
        }
    }
    Ok(false)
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
/// A miss must not fall through to `resolve_sync_roots`, which records.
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
) -> Result<PassStop> {
    let ordered = ordered_enroll(roots);
    let mut any_inserted = false;
    let mut any_error = false;
    let mut never_derived = false;
    let mut saw_vault = false;

    for root in ordered {
        let mut vault = match open_for_ingest(vault_dir) {
            OpenForIngest::Locked => {
                eprintln!("event=lock_busy");
                return Ok(PassStop::LockBusy { any_error });
            }
            OpenForIngest::Failed(err) => return Err(err),
            OpenForIngest::Ready(vault) => vault,
        };
        if !saw_vault {
            never_derived = !vault.has_derivation()?;
            saw_vault = true;
        }
        let outcome = ingest_one(&mut vault, &root.path, batch_size)?;
        any_inserted |= outcome.inserted > 0;
        any_error |= outcome.failed;
        drop(vault); // releases vault.lock before the next root
    }

    if saw_vault && (any_inserted || never_derived) {
        let vault = match Vault::open(vault_dir) {
            Ok(vault) => vault,
            Err(StoreError::Lock(_)) => {
                eprintln!("event=lock_busy");
                return Ok(PassStop::LockBusy { any_error });
            }
            Err(err) => return Err(err.into()),
        };
        if let Err(err) = vault.rebuild_derived() {
            drop(vault);
            if matches!(err, StoreError::Lock(_)) {
                eprintln!("event=lock_busy");
                return Ok(PassStop::LockBusy { any_error });
            }
            return Ok(PassStop::RebuildFailed { any_error });
        }
        drop(vault);
    }
    Ok(PassStop::Completed { any_error })
}

fn open_for_ingest(vault_dir: &Path) -> OpenForIngest {
    let opened = if vault_dir.join("vault.sqlite3").is_file() {
        Vault::open(vault_dir)
    } else {
        Vault::init(vault_dir)
    };
    match opened {
        Ok(vault) => OpenForIngest::Ready(vault),
        Err(StoreError::Lock(_)) => OpenForIngest::Locked,
        Err(err) => OpenForIngest::Failed(err.into()),
    }
}

fn ingest_one(vault: &mut Vault, root: &Path, batch_size: usize) -> Result<OneRoot> {
    let mut cfg = IngestConfig {
        roots: vec![root.to_path_buf()],
        batch_size,
        fail_fast: false,
        record_roots: false,
        ..IngestConfig::default()
    };
    let providers = vault.get_config("exclude_providers")?;
    let paths = vault.get_config("exclude_path_substrings")?;
    cfg.merge_exclusions_from_vault(providers.as_deref(), paths.as_deref());
    let out = ingest(vault, &cfg).map_err(|err| anyhow::anyhow!(err))?;
    for err in &out.errors {
        eprintln!("warn: {err}");
    }
    Ok(OneRoot {
        inserted: out.stats.inserted,
        failed: !out.errors.is_empty(),
    })
}

fn commit_status(stop: PassStop) -> (i32, bool) {
    match stop {
        PassStop::LockBusy { any_error: false } => (1, false),
        PassStop::LockBusy { any_error: true } => (2, false),
        // Exit 2 whether or not a root already failed. The file stays unwritten.
        PassStop::RebuildFailed { any_error } => (rebuild_failed(any_error), false),
        PassStop::Completed { any_error: false } => (0, true),
        PassStop::Completed { any_error: true } => (2, true),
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
    // Ingest errors do not change this exit. The file stays unwritten.
    eprintln!("event=rebuild_failed any_error={any_error}");
    2
}

fn read_policy(vault_dir: &Path, with_status: bool) -> Result<PolicyRead> {
    // A missing database must not take vault.lock or create the file.
    if !vault_dir.join("vault.sqlite3").is_file() {
        return Ok(PolicyRead::Absent);
    }
    let vault = match Vault::open(vault_dir) {
        Ok(vault) => vault,
        Err(StoreError::Lock(_)) => return Ok(PolicyRead::Locked),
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
    drop(vault); // release vault.lock before printing or ingesting
    Ok(PolicyRead::Ready(ready))
}

fn new_enrollment(prepared: &Prepared, args: &EnrollArgs, no_supervisor: bool) -> EnrollmentFile {
    // No unit installer in this build. `--no-supervisor` and the default both
    // persist null so a commit cannot leave a watcher running.
    let _ = no_supervisor;
    EnrollmentFile {
        version: 1,
        scope: "desktop".to_string(),
        include_bots: args.include_bots,
        interval_secs: args.interval_secs,
        providers: prepared.providers.clone(),
        explicit_roots: prepared.explicit.clone(),
        exclude_roots: prepared.exclude.clone(),
        supervisor: Supervisor(None),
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
    let view = PreviewView {
        vault: vault_dir,
        include_bots: args.include_bots,
        interval_secs: args.interval_secs,
        label_provisional: !vault_dir.exists(),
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
    let _ = writeln!(out, "interval_secs: {}", view.interval_secs);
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
}

fn set_owner_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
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
        let dest_dir = home.join(".pi");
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
        let view = PreviewView {
            vault: &vault,
            include_bots: false,
            interval_secs: 60,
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
        assert!(text.contains("no session contents read"));

        let value = preview_value(&view);
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["include_bots"], false);
        assert_eq!(value["interval_secs"], 60);
        assert_eq!(value["label_provisional"], false);
        assert_eq!(value["enroll"][0]["provider"], "tracked");
        assert_eq!(value["enroll"][0]["class"], "operator");
        assert_eq!(value["enroll"][0]["origin"], "already-tracked");
        assert_eq!(value["enroll"][0]["path"], "/tmp/work/notes");
        assert!(value.get("skipped_missing").unwrap().is_array());
        assert!(value.get("refused").unwrap().is_array());
        assert!(!value.to_string().contains("hello fixture"));
    }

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
        let show = command_show(home.path(), vault.path(), false, false).unwrap_err();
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
            },
        )
        .unwrap();
        assert_eq!(code, 0);
        let opened = Vault::open(vault.path()).unwrap();
        assert!(opened.known_roots().unwrap().is_empty());
        drop(opened);
        assert!(vault.path().join("vault.sqlite3").exists());
        assert!(vault.path().join("blobs").exists());
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);
        assert!(!path.exists());
        assert!(vault.path().join("vault.sqlite3").exists());
        assert!(vault.path().join("blobs").exists());
        assert_eq!(command_unenroll(vault.path()).unwrap(), 0);

        let vault = tempfile::tempdir().unwrap();
        fs::write(enrollment_path(vault.path()), desktop_policy()).unwrap();
        let code = command_sync_enrolled(
            home.path(),
            vault.path(),
            &SyncArgs {
                only_roots: vec![],
                batch_size: 64,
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
}
