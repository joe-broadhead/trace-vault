use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tv_adapters::conformance;
use tv_adapters::registry;
use tv_domain::context_pack::{
    ContextPack, ContextPackSpec, NativeSessionRef, PackRedaction, TurnTrust,
};
use tv_domain::source::home_dir;
use tv_ingest::{bind_dsh_roots, discover_sources, ingest, IngestConfig};
use tv_store::vault::StoreError;
use tv_store::verify::VerifyOptions;
use tv_store::Vault;

#[cfg(test)]
mod docs_drift;
mod enroll;

/// Process exit codes. `docs/reference/exit-codes.md` documents the same table.
pub(crate) mod exit {
    /// Success.
    pub(crate) const OK: i32 = 0;
    /// The command failed. The message on stderr says why.
    pub(crate) const ERROR: i32 = 1;
    /// The command finished, but part of it needs attention.
    pub(crate) const PARTIAL: i32 = 2;
    /// `verify` found a hard integrity failure, or `encrypt-key --status`
    /// found encryption on without a usable key.
    pub(crate) const INTEGRITY: i32 = 3;
    /// `conformance` found a failing adapter case.
    pub(crate) const CONFORMANCE: i32 = 4;
    /// `session`, `lineage` or `context-pack`: no session matched.
    pub(crate) const NOT_FOUND: i32 = 5;
    /// The command line did not parse. Same value as `EX_USAGE`.
    pub(crate) const USAGE: i32 = 64;
    /// Another process held `vault.lock` for the whole `--lock-timeout`.
    /// Retry later. Same value as `EX_TEMPFAIL` in sysexits.h.
    pub(crate) const BUSY: i32 = 75;
}

const EXIT_CODES_HELP: &str = "\
Exit codes:
  0   success
  1   error (the message on stderr says why)
  2   finished with warnings: verify incompleteness; ingest/sync/watch/enroll
      source errors or every source skipped; delete blob removal pending or
      failed; enroll rebuild failure
  3   verify found a hard integrity failure; encrypt-key --status found
      encryption on but its key missing or not matching the pinned fingerprint
  4   conformance found a failing adapter case
  5   session/lineage/context-pack: no session matched
  64  usage error: the command line did not parse
  75  vault busy: another process held vault.lock for the whole
      --lock-timeout; retry later

Read-only commands (status, verify, search, sessions, context-pack without
--refresh, ...) never take vault.lock, so they run while a sync is writing.

Environment:
  TRACE_VAULT_DIR       default for --vault
  TRACE_VAULT_KEY_FILE  encryption key file for this run, instead of the vault's
                        configured key source; must match the pinned key";

#[derive(Parser, Debug)]
#[command(
    name = "trace-vault",
    version,
    about = "Local, read-only evidence vault for coding-agent session traces",
    after_long_help = EXIT_CODES_HELP
)]
struct Cli {
    /// Vault directory (default: ~/.trace-vault)
    #[arg(long, global = true, value_name = "DIR", env = "TRACE_VAULT_DIR")]
    vault: Option<PathBuf>,

    /// Emit pretty-printed JSON
    #[arg(long, global = true, conflicts_with = "ndjson")]
    json: bool,

    /// Emit newline-delimited JSON: one compact JSON value per line. Commands
    /// that return a list print one element per line.
    #[arg(long, global = true)]
    ndjson: bool,

    /// Seconds a write command waits for another process to release
    /// vault.lock before it exits 75 (busy). 0 tries once.
    #[arg(
        long,
        global = true,
        value_name = "SECONDS",
        default_value_t = tv_store::vault::DEFAULT_LOCK_TIMEOUT.as_secs()
    )]
    lock_timeout: u64,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create an empty vault (or upgrade an existing vault's schema)
    Init,
    /// Show or set vault configuration
    ///
    /// With no option, list every key.
    Config {
        /// Set this key; requires --value
        #[arg(long, value_name = "KEY", requires = "value")]
        set: Option<String>,
        /// The value for --set
        #[arg(long, requires = "set")]
        value: Option<String>,
        /// Print one key
        #[arg(long, value_name = "KEY", conflicts_with = "set")]
        get: Option<String>,
    },
    /// Show vault counts, the last run and each provider's newest cursor time
    Status {
        /// Recount every table instead of reading the cached counts. Slow on
        /// a large vault
        #[arg(long)]
        exact: bool,
    },
    /// List the sources under roots and how each would be read, ingesting nothing
    Discover {
        /// Directory to walk. Repeatable
        #[arg(long = "root", value_name = "DIR", required = true)]
        roots: Vec<PathBuf>,
        /// Read the roots with this provider's adapter only. Repeatable
        #[arg(long, value_name = "ID")]
        provider: Vec<String>,
        /// Also list `.jsonl` and SQLite files no provider claims, as
        /// `reference` sources. Without it they are skipped and counted
        #[arg(long)]
        include_unrecognized: bool,
    },
    /// Ingest every source under roots, then rebuild derived projections
    ///
    /// The roots are recorded as tracked, so a later `sync` re-reads them.
    Ingest {
        /// Directory to walk; it must exist. Repeatable
        #[arg(long = "root", value_name = "DIR", required = true)]
        roots: Vec<PathBuf>,
        /// Read the roots with this provider's adapter only. Repeatable
        #[arg(long, value_name = "ID")]
        provider: Vec<String>,
        /// Records per committed batch
        #[arg(long, value_name = "N", default_value_t = 64)]
        batch_size: usize,
        /// Stop at the first source that fails instead of continuing
        #[arg(long)]
        fail_fast: bool,
        /// Read every source found from the start, and lift the tombstones of
        /// deleted records it observes again (each lift is audit-logged)
        #[arg(long)]
        force_rescan: bool,
        /// Rebuild derived projections after ingest (the default)
        #[arg(long, overrides_with = "no_rebuild")]
        rebuild: bool,
        /// Skip the derived rebuild. Run `rebuild` (or `sync`) later
        #[arg(long, overrides_with = "rebuild")]
        no_rebuild: bool,
        /// Also ingest `.jsonl` and SQLite files no provider claims, with the
        /// generic reference adapters. Without it they are skipped and counted
        #[arg(long)]
        include_unrecognized: bool,
    },
    /// Re-ingest the roots this vault tracks, reading only new or changed data
    ///
    /// Pass `--root` to track a store this vault has not ingested before.
    /// `--enrolled` runs the pass the scheduled job runs.
    Sync {
        /// Without --enrolled: read these roots and track them; each must
        /// exist. With --enrolled: read only these roots of the enrolled set.
        /// Repeatable
        #[arg(long = "root", value_name = "DIR")]
        roots: Vec<PathBuf>,
        /// Read the roots with this provider's adapter only. Repeatable
        #[arg(long, value_name = "ID")]
        provider: Vec<String>,
        /// Records per committed batch
        #[arg(long, value_name = "N", default_value_t = 64)]
        batch_size: usize,
        /// Ingest the roots in `enrollment.json`, each with its own provider,
        /// without recording them as tracked
        #[arg(long)]
        enrolled: bool,
        /// Also ingest `.jsonl` and SQLite files no provider claims, with the
        /// generic reference adapters. Without it they are skipped and counted
        #[arg(long)]
        include_unrecognized: bool,
    },
    /// Run `sync` every few seconds in the foreground until Ctrl-C
    ///
    /// Not a daemon. Each pass reads only data the cursors have not consumed,
    /// and a pass that finds the vault busy is skipped.
    Watch {
        /// Watch these roots instead of the tracked ones, and track them;
        /// each must exist. Repeatable
        #[arg(long = "root", value_name = "DIR")]
        roots: Vec<PathBuf>,
        /// Read the roots with this provider's adapter only. Repeatable
        #[arg(long, value_name = "ID")]
        provider: Vec<String>,
        /// Seconds between passes
        #[arg(long, value_name = "N", default_value_t = 5)]
        interval_secs: u64,
        /// Run one pass and exit with its code
        #[arg(long)]
        once: bool,
        /// Records per committed batch
        #[arg(long, value_name = "N", default_value_t = 64)]
        batch_size: usize,
        /// Also ingest `.jsonl` and SQLite files no provider claims, with the
        /// generic reference adapters. Without it they are skipped and counted
        #[arg(long)]
        include_unrecognized: bool,
    },
    /// Preview the agent session directories on this machine; --commit enrolls them
    ///
    /// `--commit` writes the enrollment policy, ingests the roots, then
    /// installs a per-user scheduled job (launchd or systemd) that runs
    /// `sync --enrolled`, unless `--no-supervisor` is set or the host is
    /// Windows.
    Enroll {
        /// Ingest resolved roots and write `enrollment.json`. Without this, preview only
        #[arg(long)]
        commit: bool,
        /// Preview only. Wins over `--commit`
        #[arg(long)]
        dry_run: bool,
        /// Also resolve the harness-relay bot stores. Default is desktop roots only
        #[arg(long)]
        include_bots: bool,
        /// Provider to enroll. Repeatable. `claude` is stored as `claude-code`
        #[arg(long = "provider", value_name = "ID")]
        providers: Vec<String>,
        /// Extra root to enroll. Repeatable. Refused when missing, or when it
        /// is the home directory or the filesystem root
        #[arg(long = "root", value_name = "DIR")]
        roots: Vec<PathBuf>,
        /// Resolved path to leave out of the enrolled set. Repeatable
        #[arg(long = "exclude-root", value_name = "DIR")]
        exclude_roots: Vec<PathBuf>,
        /// The scheduled job's period in seconds. Minimum 15
        #[arg(long, value_name = "N", default_value_t = 60)]
        interval_secs: u64,
        /// Longer interval for one provider, as `provider=seconds`. Repeatable.
        /// Minimum 15. `sync --enrolled` skips that provider until the interval
        /// has elapsed; the job still runs every --interval-secs
        #[arg(long = "provider-interval", value_name = "ID=N")]
        provider_intervals: Vec<String>,
        /// Do not install the scheduled job. The policy is still written
        #[arg(long)]
        no_supervisor: bool,
    },
    /// Print the enrollment policy and the roots it resolves to now
    Enrollment,
    /// Remove the enrollment policy and its scheduled job; the vault is kept
    Unenroll,
    /// Check raw and canonical integrity (exit 0 clean, 2 warnings, 3 failure)
    Verify {
        /// Run SQLite's full integrity_check and scan every row. By default a
        /// large vault gets quick_check and scans capped at 250k rows
        #[arg(long)]
        full: bool,
    },
    /// Show whether the vault opens, a verify summary and the adapter list
    Doctor,
    /// Run every adapter against its embedded synthetic fixtures
    Conformance,
    /// List adapter capability manifests
    Adapters,
    /// Rebuild derived projections (turns, search index, usage, lineage helpers)
    Rebuild {
        /// Print what would be rebuilt; change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Full-text search over the redacted search index
    Search {
        /// The search terms. Each is matched as a phrase; `word*` is a prefix
        query: String,
        /// Most hits to print
        #[arg(long, value_name = "N", default_value_t = 20)]
        limit: usize,
    },
    /// List sessions, newest first, with their source ids and paths
    Sessions {
        /// Most sessions to print
        #[arg(long, value_name = "N", default_value_t = 50)]
        limit: usize,
    },
    /// Show one session as JSON
    Session {
        /// A vault session id (`sess_…`) or a native session id
        id: String,
    },
    /// Show a session's events, branches, correlations and tools
    Lineage {
        /// A vault session id (`sess_…`) or a native session id
        session_id: String,
    },
    /// List repositories the sessions worked in
    Repositories {
        /// Most rows to print
        #[arg(long, value_name = "N", default_value_t = 50)]
        limit: usize,
    },
    /// List file effects: the files the sessions read or changed
    Files {
        /// Most rows to print
        #[arg(long, value_name = "N", default_value_t = 50)]
        limit: usize,
    },
    /// Show token and estimated cost totals, per session and model
    Usage,
    /// Build a bounded, deterministic Context Pack for a cross-harness handoff
    ///
    /// Needs at least one of --session, --native-session or --logical-session.
    #[command(group(
        clap::ArgGroup::new("selector")
            .required(true)
            .multiple(true)
            .args(["sessions", "native_sessions", "logical_session"])
    ))]
    ContextPack {
        /// Vault session id or native session id. Repeatable
        #[arg(long = "session", value_name = "ID")]
        sessions: Vec<String>,
        /// Origin session as `provider:native_session_id`; `provider:latest`
        /// is that provider's newest session. Repeatable
        #[arg(long = "native-session", value_name = "PROVIDER:ID")]
        native_sessions: Vec<String>,
        /// Every session tagged with this logical session id
        #[arg(long, value_name = "ID")]
        logical_session: Option<String>,
        /// Soft token budget; every drop is recorded in the pack
        #[arg(long, value_name = "N", default_value_t = 12000)]
        budget_tokens: usize,
        /// Hard cap on the serialized size, in bytes
        #[arg(long, value_name = "N", default_value_t = 262144)]
        max_pack_bytes: usize,
        /// `default` masks known credential formats, `strict` also masks
        /// random-looking tokens, `none` masks nothing
        #[arg(long, value_enum, value_name = "POLICY", default_value = "default")]
        redaction: RedactionArg,
        /// Include tool output as untrusted turns (default: excluded)
        #[arg(long, default_value_t = false)]
        include_tool_output: bool,
        /// Include `working_state`: the files, tools and repositories the
        /// sessions touched (the default)
        #[arg(long, overrides_with = "no_file_effects")]
        include_file_effects: bool,
        /// Leave out `working_state`; its bytes go to turns
        #[arg(long, overrides_with = "include_file_effects")]
        no_file_effects: bool,
        /// `json`, or `markdown` for reading (not a wire format)
        #[arg(long, value_enum, default_value = "json")]
        format: PackFormatArg,
        /// Write the pack to this file (mode 0600) instead of stdout
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// Ingest the origin providers' default stores, plus roots this vault
        /// already tracks, before building the pack. With `--refresh-root`,
        /// only those roots are read. A refresh that fails or finds the vault
        /// busy is a warning: the pack is built from data already ingested
        #[arg(long, default_value_t = false)]
        refresh: bool,
        /// Root to refresh from instead; repeatable. Only used with `--refresh`
        #[arg(long = "refresh-root", value_name = "DIR")]
        refresh_roots: Vec<PathBuf>,
    },
    /// Export sessions, events, correlations and turns as JSON files
    Export {
        /// Directory to write the export to
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Also export raw payloads; with --ndjson-events, unredacted event payloads
        #[arg(long)]
        include_raw: bool,
        /// Write `events.ndjson` (one redacted event per line) instead of the bundle
        #[arg(long)]
        ndjson_events: bool,
    },
    /// Back up the vault database and blobs
    ///
    /// The encryption key is not copied unless --include-key is given; back
    /// it up separately.
    Backup {
        /// Directory to write the backup to
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Copy the encryption key into the backup (`keys-<id>/master.key`)
        #[arg(long)]
        include_key: bool,
    },
    /// Restore a backup into a vault directory, keeping any vault it replaces
    ///
    /// The backup is staged, verified and re-projected before it is adopted.
    /// An existing directory is moved aside and kept, never deleted. `--vault`
    /// is not opened; only its encryption key, if any, is read.
    Restore {
        /// The `vault-backup-<id>.sqlite3` file written by `backup`
        #[arg(long, value_name = "FILE")]
        from: PathBuf,
        /// The vault directory to create or replace
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    /// Remove blob files no record references
    Gc {
        /// Report what would be removed; remove nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Mark old quarantined records excluded (their payloads are kept)
    Retention {
        /// Age cutoff in days
        #[arg(long, value_name = "N", default_value_t = 90)]
        older_than_days: u64,
        /// Count what would change; change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Print a shell completion script
    Completions {
        /// The shell to complete for
        #[arg(value_enum)]
        shell: ShellKind,
    },
    /// Write a redacted support bundle (no raw payloads)
    SupportBundle {
        /// Directory to write the bundle to
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// Enable at-rest encryption of oversized records, or inspect or move its key
    ///
    /// Without --key-file or --keychain the key is kept in keys/master.key
    /// inside the vault. On a vault that is already encrypted, --key-file or
    /// --keychain moves the existing key there.
    EncryptKey {
        /// Keep the key in this file: an absolute path outside the vault.
        /// An existing key file is adopted; otherwise a new key is written (0600)
        #[arg(long, value_name = "FILE", conflicts_with_all = ["keychain", "status", "reencrypt"])]
        key_file: Option<PathBuf>,
        /// Keep the key in the macOS login keychain (read with /usr/bin/security)
        #[arg(long, conflicts_with_all = ["status", "reencrypt"])]
        keychain: bool,
        /// Keychain service name for --keychain
        #[arg(long, value_name = "NAME", requires = "keychain", default_value = tv_store::keys::DEFAULT_KEYCHAIN_SERVICE)]
        keychain_service: String,
        /// Keychain account name for --keychain (default: the vault path)
        #[arg(long, value_name = "NAME", requires = "keychain")]
        keychain_account: Option<String>,
        /// Show encryption state, key source, and leftover plaintext; changes nothing
        #[arg(long, conflicts_with = "reencrypt")]
        status: bool,
        /// Encrypt blobs and seal database copies written before encryption was enabled
        #[arg(long)]
        reencrypt: bool,
        /// With --reencrypt: report what would change without changing it
        #[arg(long, requires = "reencrypt")]
        dry_run: bool,
    },
    /// Delete evidence by provenance; the agents' own files are never touched
    ///
    /// The record is redacted and tombstoned, and everything derived from it
    /// is removed. Give exactly one of --raw-record-id or --source-id.
    #[command(group(
        clap::ArgGroup::new("target")
            .required(true)
            .args(["raw_record_id", "source_id"])
    ))]
    Delete {
        /// Raw record to delete (`lineage --json` lists each event's)
        #[arg(long, value_name = "ID")]
        raw_record_id: Option<String>,
        /// Delete every raw record of this source (the `source_id` that
        /// `sessions` prints)
        #[arg(long, value_name = "ID")]
        source_id: Option<String>,
        /// Tombstone expiry in days. Omit for a tombstone that stays until
        /// `ingest --force-rescan` re-reads the record and removes it
        #[arg(long, value_name = "N")]
        expires_in_days: Option<u64>,
        /// Print the plan; change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// List tombstones, active and expired
    Tombstones {
        /// Remove expired tombstones first
        #[arg(long)]
        purge_expired: bool,
    },
}

#[derive(Clone, Debug, ValueEnum)]
enum ShellKind {
    Bash,
    Zsh,
    Fish,
}

#[derive(Clone, Debug, ValueEnum)]
enum RedactionArg {
    Default,
    Strict,
    None,
}

#[derive(Clone, Debug, ValueEnum)]
enum PackFormatArg {
    Json,
    Markdown,
}

/// Split `provider:native_id` and store the canonical provider.
///
/// `claude:latest` queries `claude-code`. `opencode2` queries `opencode`.
fn native_session_parts(raw: &str) -> anyhow::Result<(&str, &str)> {
    let Some((provider, native)) = raw.split_once(':') else {
        anyhow::bail!("--native-session must be provider:native_id, got {raw}");
    };
    if provider.is_empty() || native.is_empty() {
        anyhow::bail!("--native-session must be provider:native_id, got {raw}");
    }
    Ok((tv_adapters::registry::canonical_provider(provider), native))
}

/// Distinct canonical providers named by `--native-session`.
///
/// A selector that does not parse is skipped here. Pack build reports it.
fn origin_providers(native_sessions: &[String]) -> Vec<String> {
    let mut origins = Vec::new();
    for raw in native_sessions {
        if let Ok((provider, _)) = native_session_parts(raw) {
            if !origins.iter().any(|have| have == provider) {
                origins.push(provider.to_string());
            }
        }
    }
    origins
}

/// Human-readable rendering of a Context Pack (for operator inspection; not a
/// wire format and not consumed by harness-relay).
fn render_pack_markdown(pack: &ContextPack) -> String {
    let mut s = format!(
        "# Context Pack {} (v{})\n\n",
        pack.pack_id, pack.pack_version
    );
    if let Some(ls) = &pack.logical_session_id {
        writeln!(s, "logical_session_id: {ls}").unwrap();
    }
    writeln!(s, "generated_at: {}", pack.generated_at).unwrap();
    write!(s, "tokens~{}\n\n## Origin\n\n", pack.budget.token_estimate).unwrap();
    for seg in &pack.origin.segments {
        writeln!(
            s,
            "- {} native={} vault={}",
            seg.harness,
            seg.native_session_id.as_deref().unwrap_or("-"),
            seg.vault_session_id
        )
        .unwrap();
    }
    write!(s, "\n## Turns ({})\n", pack.turns.len()).unwrap();
    for t in &pack.turns {
        let trust = match t.trust {
            TurnTrust::User => "user",
            TurnTrust::Model => "model",
            TurnTrust::Tool => "tool",
            TurnTrust::UntrustedToolOutput => "untrusted_tool_output",
            TurnTrust::HarnessInjected => "harness_injected",
        };
        write!(s, "\n### {:?} ({trust})\n", t.role).unwrap();
        s.push_str(&t.text);
        s.push('\n');
    }
    if let Some(w) = &pack.working_state {
        s.push_str("\n## Working state\n");
        for f in &w.files {
            writeln!(s, "- file {} ({})", f.path, f.effect).unwrap();
        }
        for t in &w.tools {
            writeln!(s, "- tool {} ({})", t.name, t.status).unwrap();
        }
        for r in &w.repositories {
            writeln!(
                s,
                "- repo {} branch={}",
                r.remote.as_deref().unwrap_or("-"),
                r.branch.as_deref().unwrap_or("-")
            )
            .unwrap();
        }
    }
    if !pack.budget.elided.is_empty() {
        s.push_str("\n## Elided\n");
        for e in &pack.budget.elided {
            writeln!(s, "- {:?}: {}", e.kind, e.reason).unwrap();
        }
    }
    write!(s, "\n<!-- integrity sha256:{} -->\n", pack.integrity.hex).unwrap();
    s
}

fn default_vault() -> PathBuf {
    match home_dir() {
        Some(home) => home.join(".trace-vault"),
        None => PathBuf::from(".trace-vault"),
    }
}

pub(crate) fn print_out(
    json: bool,
    ndjson: bool,
    value: &impl serde::Serialize,
    human: impl FnOnce(),
) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else if ndjson {
        print!("{}", ndjson_lines(value)?);
    } else {
        human();
    }
    Ok(())
}

/// One compact JSON value per line: each element of a top-level array, or
/// the whole value otherwise.
fn ndjson_lines(value: &impl serde::Serialize) -> Result<String> {
    let mut out = String::new();
    match serde_json::to_value(value)? {
        serde_json::Value::Array(items) => {
            for item in items {
                out.push_str(&serde_json::to_string(&item)?);
                out.push('\n');
            }
        }
        other => {
            out.push_str(&serde_json::to_string(&other)?);
            out.push('\n');
        }
    }
    Ok(out)
}

/// Open the vault for a command that only reads. No `vault.lock` is taken.
///
/// A vault written by an older build is upgraded once through a writer open,
/// which waits for `vault.lock` like any write command; the read itself then
/// runs on a read-only handle.
pub(crate) fn open_reader(root: &Path, lock_timeout: Duration) -> Result<Vault, StoreError> {
    match Vault::open_read_only(root) {
        Err(StoreError::SchemaUpgradeRequired { .. }) => {
            drop(Vault::open_with_lock_timeout(root, lock_timeout)?);
            Vault::open_read_only(root)
        }
        other => other,
    }
}

/// [`open_reader`] for a command that needs an existing vault.
fn open_existing_reader(root: &Path, lock_timeout: Duration) -> Result<Vault> {
    open_reader(root, lock_timeout).map_err(|err| missing_vault_hint(root, err))
}

/// Open an existing vault for writing, waiting up to `lock_timeout`.
fn open_writer(root: &Path, lock_timeout: Duration) -> Result<Vault> {
    Vault::open_with_lock_timeout(root, lock_timeout).map_err(|err| missing_vault_hint(root, err))
}

/// Open the vault for writing, creating it only when it does not exist yet.
/// Any other open error (busy, newer schema, corruption) is returned as is.
fn open_or_init(root: &Path, lock_timeout: Duration) -> Result<Vault> {
    match Vault::open_with_lock_timeout(root, lock_timeout) {
        Err(StoreError::NotFound(_)) => Ok(Vault::init_with_lock_timeout(root, lock_timeout)?),
        other => Ok(other?),
    }
}

fn missing_vault_hint(root: &Path, err: StoreError) -> anyhow::Error {
    match err {
        StoreError::NotFound(_) => anyhow::anyhow!(
            "no vault at {}; run `trace-vault init` (or `ingest --root <dir>`) first",
            root.display()
        ),
        other => other.into(),
    }
}

/// The error and its causes, joined with `: `. A cause whose text the
/// message already ends with is skipped: `StoreError::Io` and friends print
/// their source, which the chain would otherwise repeat.
fn render_error(err: &anyhow::Error) -> String {
    let mut out = String::new();
    for cause in err.chain() {
        let text = cause.to_string();
        if out.ends_with(&text) {
            continue;
        }
        if !out.is_empty() {
            out.push_str(": ");
        }
        out.push_str(&text);
    }
    out
}

/// True when the error chain holds [`StoreError::Busy`].
fn is_busy(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<StoreError>(),
            Some(StoreError::Busy { .. })
        )
    })
}

fn apply_vault_exclusions(v: &Vault, cfg: &mut IngestConfig) {
    let ep = v.get_config("exclude_providers").ok().flatten();
    let ex = v.get_config("exclude_path_substrings").ok().flatten();
    cfg.merge_exclusions_from_vault(ep.as_deref(), ex.as_deref());
}

struct RunIngestOpts {
    fail_fast: bool,
    force_rescan: bool,
    rebuild: bool,
    rebuild_if_changed: bool,
    json: bool,
    ndjson: bool,
    quiet: bool,
    /// Default true so `..Default::default()` stays on the recording path.
    /// Enrolled passes set this false; there is no CLI flag for it yet.
    record_roots: bool,
    /// How long to wait for `vault.lock`.
    lock_timeout: Duration,
    include_unrecognized: bool,
}

impl Default for RunIngestOpts {
    fn default() -> Self {
        Self {
            fail_fast: false,
            force_rescan: false,
            rebuild: false,
            rebuild_if_changed: false,
            json: false,
            ndjson: false,
            quiet: false,
            record_roots: true,
            lock_timeout: tv_store::vault::DEFAULT_LOCK_TIMEOUT,
            include_unrecognized: false,
        }
    }
}

/// Open (or init) the vault at `root` and run one incremental ingest over
/// `roots`. `opts.quiet` suppresses the human summary — used by
/// `context-pack --refresh`, where stdout must carry only the pack.
fn run_ingest(
    root: &Path,
    roots: Vec<PathBuf>,
    providers: Vec<String>,
    batch_size: usize,
    opts: RunIngestOpts,
) -> Result<(i32, u64)> {
    let mut v = open_or_init(root, opts.lock_timeout)?;
    let mut cfg = IngestConfig {
        roots,
        batch_size,
        fail_fast: opts.fail_fast,
        force_rescan: opts.force_rescan,
        record_roots: opts.record_roots,
        include_unrecognized: opts.include_unrecognized,
        ..IngestConfig::default()
    };
    if !providers.is_empty() {
        cfg.providers = Some(providers);
    }
    bind_dsh_roots(&mut cfg, None);
    apply_vault_exclusions(&v, &mut cfg);
    if opts.force_rescan {
        let _ = v.purge_expired_tombstones();
    }
    let out = ingest(&mut v, &cfg).map_err(|e| anyhow::anyhow!(e))?;
    let dropped = out.sources_all_skipped();
    if dropped {
        let (included, skipped, rejected) = out.discovery_counts();
        eprintln!(
            "event=sources_skipped included={included} skipped={skipped} rejected={rejected}"
        );
    }
    let changed = opts.force_rescan || out.stats.inserted > 0;
    let mut derive_stats = None;
    // A refresh (`opts.rebuild_if_changed`) skips the derived rebuild when nothing
    // new landed, so a no-op refresh stays fast instead of re-deriving. It still
    // rebuilds if the vault has never derived, or the pack would have no turns.
    if opts.rebuild && (!opts.rebuild_if_changed || changed || !v.has_derivation()?) {
        derive_stats = Some(v.rebuild_derived()?);
    }
    if opts.quiet {
        // Only report activity, so a refresh/watch pass that found nothing new
        // stays silent.
        if changed {
            eprintln!(
                "refreshed: sources={} inserted={} previously_seen={} quarantined={} failed={}",
                out.sources_processed,
                out.stats.inserted,
                out.stats.previously_seen,
                out.stats.quarantined,
                out.stats.failed
            );
        }
        for e in &out.errors {
            eprintln!("warn: {e}");
        }
    } else {
        let payload = serde_json::json!({
            "ingest": out,
            "derived": derive_stats,
        });
        print_out(opts.json, opts.ndjson, &payload, || {
            println!("run {}", out.run_id);
            println!(
                "sources={} observed={} inserted={} previously_seen={} quarantined={} failed={}",
                out.sources_processed,
                out.stats.observed,
                out.stats.inserted,
                out.stats.previously_seen,
                out.stats.quarantined,
                out.stats.failed
            );
            if out.unrecognized > 0 {
                println!(
                    "unrecognized={} (not ingested; --include-unrecognized reads them with the generic reference adapter)",
                    out.unrecognized
                );
            }
            if let Some(d) = &derive_stats {
                println!(
                    "derived turns={} search_docs={} branches={} correlations={}",
                    d.turns, d.search_docs, d.branches, d.correlations
                );
            }
            for e in &out.errors {
                eprintln!("warn: {e}");
            }
        })?;
    }
    Ok((
        if out.errors.is_empty() && !dropped {
            exit::OK
        } else {
            exit::PARTIAL
        },
        out.stats.inserted,
    ))
}

/// Refuse an explicit `--root` that does not exist. Discovery would only
/// reject it, and the pass would succeed having read nothing.
fn require_roots_exist(roots: &[PathBuf]) -> Result<()> {
    for root in roots {
        if !root.exists() {
            bail!("--root does not exist: {}", root.display());
        }
    }
    Ok(())
}

/// Roots for `sync`/`watch`: the explicit `--root`s, else the roots this vault
/// already tracks (`None` means the vault tracks nothing yet, so the caller can
/// guide instead of walking a store the user never opted into).
fn resolve_sync_roots(
    root: &Path,
    explicit: Vec<PathBuf>,
    lock_timeout: Duration,
) -> Result<Option<Vec<PathBuf>>> {
    if !explicit.is_empty() {
        return Ok(Some(explicit));
    }
    let known = match open_reader(root, lock_timeout) {
        Ok(v) => v.known_roots()?,
        Err(StoreError::NotFound(_)) => Vec::new(),
        Err(err) => return Err(err.into()),
    };
    Ok(if known.is_empty() { None } else { Some(known) })
}

/// `context-pack --refresh`: ingest the origin providers' stores and the
/// roots this vault tracks, or only `refresh_roots` when given.
fn refresh_for_pack(
    root: &Path,
    native_sessions: &[String],
    refresh_roots: Vec<PathBuf>,
    lock_timeout: Duration,
) -> Result<()> {
    // Ingest only: a Context Pack reads canonical events, so it does not need
    // the global derived rebuild (which scans every event, seconds to minutes
    // on a large vault). Derived projections are refreshed by
    // `sync`/`watch`/`rebuild`.
    let quiet = || RunIngestOpts {
        quiet: true,
        lock_timeout,
        ..Default::default()
    };
    if !refresh_roots.is_empty() {
        // `--refresh-root` is the entire set. The origin provider is not
        // forced onto it: the operator named these paths.
        run_ingest(root, refresh_roots, Vec::new(), 64, quiet())?;
        return Ok(());
    }
    let known = match open_reader(root, lock_timeout) {
        Ok(v) => v.known_roots()?,
        Err(StoreError::NotFound(_)) => Vec::new(),
        Err(err) => return Err(err.into()),
    };
    // Force each origin only onto that provider's own stores. An absolute
    // OpenClaw `state_dir` does not contain the word "openclaw", so a union
    // with an empty provider list would classify it as reference. Tracked
    // roots stay unforced.
    let mut covered = Vec::new();
    if let Some(home) = home_dir() {
        for provider in origin_providers(native_sessions) {
            let fresh: Vec<PathBuf> = tv_ingest::refresh_roots(&home, &[provider.as_str()], &[])
                .into_iter()
                .filter(|path| !covered.iter().any(|have: &PathBuf| have == path))
                .collect();
            if fresh.is_empty() {
                continue;
            }
            covered.extend(fresh.iter().cloned());
            run_ingest(root, fresh, vec![provider], 64, quiet())?;
        }
    }
    let rest: Vec<PathBuf> = known
        .into_iter()
        .filter(|path| path.exists() && !covered.iter().any(|have| have == path))
        .collect();
    if !rest.is_empty() {
        run_ingest(root, rest, Vec::new(), 64, quiet())?;
    }
    Ok(())
}

fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            // `--help` and `--version` print to stdout and succeed.
            let _ = err.print();
            std::process::exit(if err.use_stderr() {
                exit::USAGE
            } else {
                exit::OK
            });
        }
    };
    let code = match run(cli) {
        Ok(c) => c,
        Err(e) if is_busy(&e) => {
            eprintln!("error: {}", render_error(&e));
            eprintln!(
                "hint: another trace-vault process (sync, watch, or an enrolled job) is \
                 writing; retry, or raise --lock-timeout"
            );
            exit::BUSY
        }
        Err(e) => {
            eprintln!("error: {}", render_error(&e));
            exit::ERROR
        }
    };
    std::process::exit(code);
}

fn run(cli: Cli) -> Result<i32> {
    let root = cli.vault.unwrap_or_else(default_vault);
    let json = cli.json;
    let ndjson = cli.ndjson;
    let lock_timeout = Duration::from_secs(cli.lock_timeout);

    match cli.cmd {
        Command::Init => {
            let v = Vault::init_with_lock_timeout(&root, lock_timeout).context("init vault")?;
            let status = v.status()?;
            print_out(json, ndjson, &status, || {
                println!("initialized vault at {}", status.root.display());
                println!(
                    "contract={} schema_user_version={}",
                    status.contract_version, status.schema_user_version
                );
            })?;
            Ok(exit::OK)
        }
        Command::Config { set, value, get } => {
            if let Some(k) = set {
                // clap requires --value with --set.
                let val = value.context("--set needs --value")?;
                let v = open_or_init(&root, lock_timeout)?;
                v.set_config(&k, &val)?;
                print_out(
                    json,
                    ndjson,
                    &serde_json::json!({"set": k, "value": val}),
                    || {
                        println!("set {k}={val}");
                    },
                )?;
                return Ok(exit::OK);
            }
            let v = open_existing_reader(&root, lock_timeout)?;
            if let Some(k) = get {
                let val = v.get_config(&k)?;
                print_out(
                    json,
                    ndjson,
                    &serde_json::json!({"key": k, "value": val}),
                    || match val {
                        Some(x) => println!("{k}={x}"),
                        None => println!("{k}=(unset)"),
                    },
                )?;
                return Ok(exit::OK);
            }
            let all = v.list_config()?;
            print_out(json, ndjson, &all, || {
                if all.is_empty() {
                    println!("(no config keys)");
                }
                for (k, val) in &all {
                    println!("{k}={val}");
                }
            })?;
            Ok(exit::OK)
        }
        Command::Status { exact } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let status = if exact {
                v.status_exact()?
            } else {
                v.status()?
            };
            print_out(json, ndjson, &status, || {
                println!("vault: {}", status.root.display());
                println!(
                    "contract={} schema={}",
                    status.contract_version, status.schema_user_version
                );
                println!(
                    "installations={} sources={} raw={} sessions={} events={} blobs={} quarantine={}",
                    status.installations,
                    status.sources,
                    status.raw_records,
                    status.sessions,
                    status.events,
                    status.blobs,
                    status.quarantine
                );
                if let Some(r) = &status.last_run_id {
                    println!(
                        "last_run={} state={}",
                        r,
                        status.last_run_state.as_deref().unwrap_or("")
                    );
                }
                if !status.provider_watermarks.is_empty() {
                    println!("provider_watermarks:");
                    for (provider, at) in &status.provider_watermarks {
                        println!("  {provider} {at}");
                    }
                }
            })?;
            Ok(exit::OK)
        }
        Command::Discover {
            roots,
            provider,
            include_unrecognized,
        } => {
            let mut cfg = IngestConfig {
                roots,
                include_unrecognized,
                ..IngestConfig::default()
            };
            if !provider.is_empty() {
                cfg.providers = Some(provider);
            }
            bind_dsh_roots(&mut cfg, None);
            // Optional exclusion policy from vault config when vault exists.
            if let Ok(v) = open_reader(&root, lock_timeout) {
                apply_vault_exclusions(&v, &mut cfg);
            }
            let report = discover_sources(&cfg);
            let unrecognized = report.unrecognized();
            let payload = serde_json::json!({
                "installation": report.installation,
                "results": report.results,
                "unrecognized": unrecognized,
            });
            print_out(json, ndjson, &payload, || {
                println!("installation {}", report.installation.id);
                for r in &report.results {
                    let path = r
                        .source
                        .as_ref()
                        .map(|s| s.path.display().to_string())
                        .unwrap_or_else(|| "-".into());
                    println!("{:?} {} — {}", r.decision, path, r.reason);
                }
                if unrecognized > 0 {
                    println!(
                        "unrecognized={unrecognized} (skipped; --include-unrecognized reads them with the generic reference adapter)"
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::Ingest {
            roots,
            provider,
            batch_size,
            fail_fast,
            force_rescan,
            rebuild: _,
            no_rebuild,
            include_unrecognized,
        } => {
            require_roots_exist(&roots)?;
            run_ingest(
                &root,
                roots,
                provider,
                batch_size,
                RunIngestOpts {
                    fail_fast,
                    force_rescan,
                    rebuild: !no_rebuild,
                    json,
                    ndjson,
                    lock_timeout,
                    include_unrecognized,
                    ..Default::default()
                },
            )
            .map(|(code, _)| code)
        }
        Command::Sync {
            roots,
            provider,
            batch_size,
            enrolled,
            include_unrecognized,
        } => {
            if enrolled {
                if include_unrecognized {
                    bail!("--include-unrecognized does not apply to --enrolled: each enrolled root is read by its own provider");
                }
                // The file is the provider set. The recording upsert is `run_ingest`
                // with the default `record_roots: true`. A miss must stay an error
                // so it cannot fall through to that call.
                let home = enroll::current_home()?;
                return enroll::command_sync_enrolled(
                    &home,
                    &root,
                    &enroll::SyncArgs {
                        only_roots: roots,
                        batch_size,
                        lock_timeout,
                    },
                );
            }
            require_roots_exist(&roots)?;
            let Some(roots) = resolve_sync_roots(&root, roots, lock_timeout)? else {
                eprintln!(
                    "nothing tracked yet; run `trace-vault ingest --root <dir>` once \
                     (or `sync --root <dir>`), then `sync` keeps it fresh"
                );
                return Ok(exit::OK);
            };
            run_ingest(
                &root,
                roots,
                provider,
                batch_size,
                RunIngestOpts {
                    rebuild: true,
                    rebuild_if_changed: true,
                    json,
                    ndjson,
                    lock_timeout,
                    include_unrecognized,
                    ..Default::default()
                },
            )
            .map(|(code, _)| code)
        }
        Command::Watch {
            roots,
            provider,
            interval_secs,
            once,
            batch_size,
            include_unrecognized,
        } => {
            if interval_secs == 0 {
                bail!("--interval-secs must be at least 1");
            }
            require_roots_exist(&roots)?;
            let Some(roots) = resolve_sync_roots(&root, roots, lock_timeout)? else {
                eprintln!(
                    "nothing tracked yet; run `trace-vault ingest --root <dir>` once \
                     (or `watch --root <dir>`), then `watch` keeps it fresh"
                );
                return Ok(exit::OK);
            };
            eprintln!(
                "watching {} root(s) every {}s (foreground; Ctrl-C to stop):{}",
                roots.len(),
                interval_secs,
                roots
                    .iter()
                    .map(|r| format!("\n  {}", r.display()))
                    .collect::<String>()
            );
            loop {
                let pass = run_ingest(
                    &root,
                    roots.clone(),
                    provider.clone(),
                    batch_size,
                    RunIngestOpts {
                        rebuild: true,
                        rebuild_if_changed: true,
                        quiet: true,
                        lock_timeout,
                        include_unrecognized,
                        ..Default::default()
                    },
                );
                match pass {
                    Ok((code, _)) if once => return Ok(code),
                    Ok(_) => {}
                    // Another writer is ingesting; the next pass catches up.
                    Err(err) if !once && is_busy(&err) => {
                        eprintln!("warn: {}; skipping this pass", render_error(&err));
                    }
                    Err(err) => return Err(err),
                }
                std::thread::sleep(Duration::from_secs(interval_secs));
            }
        }
        Command::Enroll {
            commit,
            dry_run,
            include_bots,
            providers,
            roots,
            exclude_roots,
            interval_secs,
            provider_intervals,
            no_supervisor,
        } => {
            let home = enroll::current_home()?;
            let mode = if dry_run || !commit {
                enroll::EnrollMode::Preview
            } else {
                enroll::EnrollMode::Commit { no_supervisor }
            };
            enroll::command_enroll(
                &home,
                &root,
                &enroll::EnrollArgs {
                    mode,
                    include_bots,
                    providers,
                    roots,
                    exclude_roots,
                    interval_secs,
                    batch_size: 64,
                    provider_intervals,
                    lock_timeout,
                },
                json,
                ndjson,
            )
        }
        Command::Enrollment => {
            let home = enroll::current_home()?;
            enroll::command_show(&home, &root, json, ndjson, lock_timeout)
        }
        Command::Unenroll => enroll::command_unenroll(&root),
        Command::Verify { full } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let report = v.verify_with(&VerifyOptions {
                full_integrity: full,
            })?;
            print_out(json, ndjson, &report, || {
                println!(
                    "ok={} raw={} quarantine={} fk_violations={}",
                    report.ok,
                    report.raw_count,
                    report.quarantine_count,
                    report.foreign_key_violations
                );
                for n in &report.notes {
                    println!("note: {n}");
                }
            })?;
            // 0 clean · 2 incompleteness warnings (e.g. open tool pairs) · 3 hard integrity fail
            let incompleteness = report.tool_half_orphans > 0
                || report
                    .notes
                    .iter()
                    .any(|n| n.starts_with("incompleteness:"));
            Ok(if !report.ok {
                exit::INTEGRITY
            } else if incompleteness {
                exit::PARTIAL
            } else {
                exit::OK
            })
        }
        Command::Doctor => {
            let mut notes = vec![];
            match open_reader(&root, lock_timeout) {
                Ok(v) => {
                    let s = v.status()?;
                    notes.push(format!("vault_ok root={}", s.root.display()));
                    let rep = v.verify()?;
                    notes.push(format!("verify_ok={}", rep.ok));
                    let docs: i64 = v
                        .conn()
                        .query_row("SELECT COUNT(*) FROM search_docs", [], |r| r.get(0))
                        .unwrap_or(0);
                    notes.push(format!("search_docs={docs}"));
                }
                Err(e) => notes.push(format!("vault_unavailable: {e}")),
            }
            let manifests = registry::list_manifests();
            notes.push(format!("adapters={}", manifests.len()));
            let payload = serde_json::json!({"notes": notes, "adapters": manifests});
            print_out(json, ndjson, &payload, || {
                for n in &notes {
                    println!("{n}");
                }
                for m in &manifests {
                    println!(
                        "adapter {} provider={} parser={}",
                        m.name, m.provider, m.parser_version
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::Conformance => {
            let report = conformance::run_all_suites();
            print_out(json, ndjson, &report, || {
                println!("passed={}", report.passed);
                for r in &report.reports {
                    println!("adapter={} passed={}", r.adapter, r.passed);
                    for c in &r.cases {
                        println!(
                            "  {} {} — {}",
                            if c.ok { "PASS" } else { "FAIL" },
                            c.name,
                            c.detail
                        );
                    }
                }
            })?;
            Ok(if report.passed {
                exit::OK
            } else {
                exit::CONFORMANCE
            })
        }
        Command::Adapters => {
            let manifests = registry::list_manifests();
            print_out(json, ndjson, &manifests, || {
                for m in &manifests {
                    println!("{} ({})", m.name, m.provider);
                }
            })?;
            Ok(exit::OK)
        }
        Command::Rebuild { dry_run } => {
            if dry_run {
                open_existing_reader(&root, lock_timeout)?;
                let payload = serde_json::json!({
                    "dry_run": true,
                    "would_rebuild": ["turns","branches","correlations","usage","file_effects","repositories","search_fts"],
                    "derivation_version": tv_store::DERIVATION_VERSION,
                });
                print_out(json, ndjson, &payload, || {
                    println!(
                        "dry-run: would rebuild derived projections ({})",
                        tv_store::DERIVATION_VERSION
                    );
                })?;
                return Ok(exit::OK);
            }
            let v = open_writer(&root, lock_timeout)?;
            let stats = v.rebuild_derived()?;
            print_out(json, ndjson, &stats, || {
                println!(
                    "rebuilt turns={} branches={} correlations={} usage={} search_docs={} file_effects={} repos={}",
                    stats.turns,
                    stats.branches,
                    stats.correlations,
                    stats.usage_records,
                    stats.search_docs,
                    stats.file_effects,
                    stats.repositories
                );
            })?;
            Ok(exit::OK)
        }
        Command::Search { query, limit } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let hits = v.search(&query, limit)?;
            print_out(json, ndjson, &hits, || {
                if hits.is_empty() {
                    println!("(no hits)");
                }
                for h in &hits {
                    println!(
                        "[{}] {} session={} event={} — {}",
                        h.kind,
                        h.title.as_deref().unwrap_or(""),
                        h.session_id.as_deref().unwrap_or(""),
                        h.event_id.as_deref().unwrap_or(""),
                        h.snippet
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::Sessions { limit } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let rows = v.list_sessions(limit)?;
            print_out(json, ndjson, &rows, || {
                for s in &rows {
                    println!(
                        "{} provider={} events={} turns={} native={} source_id={} source={}",
                        s.id,
                        s.provider,
                        s.event_count,
                        s.turn_count,
                        s.native_session_id.as_deref().unwrap_or("-"),
                        s.source_id.as_deref().unwrap_or("-"),
                        s.source_path.as_deref().unwrap_or("-")
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::Session { id } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let row = v.get_session(&id)?;
            match row {
                Some(s) => {
                    print_out(json, ndjson, &s, || {
                        println!("{}", serde_json::to_string_pretty(&s).unwrap());
                    })?;
                    Ok(exit::OK)
                }
                None => {
                    eprintln!("session not found: {id}");
                    Ok(exit::NOT_FOUND)
                }
            }
        }
        Command::Lineage { session_id } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            if v.get_session(&session_id)?.is_none() {
                eprintln!("session not found: {session_id}");
                return Ok(exit::NOT_FOUND);
            }
            let g = v.lineage(&session_id)?;
            print_out(json, ndjson, &g, || {
                println!("session {}", g.session_id);
                println!(
                    "events={} branches={} correlations={} tools={}",
                    g.events.len(),
                    g.branches.len(),
                    g.correlations.len(),
                    g.tools.len()
                );
                for e in g.events.iter().take(30) {
                    println!(
                        "  [{}] {} {} parent={:?}",
                        e.sequence.unwrap_or(-1),
                        e.event_type,
                        e.native_type,
                        e.parent_event_id
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::Repositories { limit } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let rows = v.list_repositories(limit)?;
            print_out(json, ndjson, &rows, || {
                for r in &rows {
                    println!("{}", serde_json::to_string(r).unwrap());
                }
            })?;
            Ok(exit::OK)
        }
        Command::Files { limit } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let rows = v.list_file_effects(limit)?;
            print_out(json, ndjson, &rows, || {
                for r in &rows {
                    println!("{}", serde_json::to_string(r).unwrap());
                }
            })?;
            Ok(exit::OK)
        }
        Command::Usage => {
            let v = open_existing_reader(&root, lock_timeout)?;
            let rows = v.usage_summary()?;
            let totals = v.usage_totals()?;
            let payload = serde_json::json!({ "totals": totals, "by_session": rows });
            print_out(json, ndjson, &payload, || {
                println!(
                    "totals records={} in={} out={} cache_r={} cache_w={} reasoning={} native_usd={:?} est_usd={:?}",
                    totals.get("records").and_then(|x| x.as_i64()).unwrap_or(0),
                    totals.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0),
                    totals.get("output_tokens").and_then(|x| x.as_i64()).unwrap_or(0),
                    totals
                        .get("cache_read_tokens")
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0),
                    totals
                        .get("cache_write_tokens")
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0),
                    totals
                        .get("reasoning_tokens")
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0),
                    totals.get("native_cost_usd").and_then(|x| x.as_f64()),
                    totals.get("estimated_cost_usd").and_then(|x| x.as_f64()),
                );
                // Say how far the cost figures can be trusted.
                if let Some(conf) = totals
                    .get("native_cost_confidence")
                    .and_then(|x| x.as_str())
                {
                    println!(
                        "pricing: estimated_cost is approximate; native_cost_confidence={conf}"
                    );
                }
                if let Some(notes) = totals.get("pricing_notes").and_then(|x| x.as_array()) {
                    for n in notes {
                        if let Some(s) = n.as_str() {
                            println!("  note: {s}");
                        }
                    }
                }
                if rows.is_empty() {
                    println!("(no usage records — run rebuild after ingest)");
                }
                for u in &rows {
                    println!(
                        "session={:?} provider={:?} model={:?} in={} out={} cache_r={} cache_w={} reason={} native_usd={:?} est_usd={:?} n={}",
                        u.session_id,
                        u.provider,
                        u.model,
                        u.input_tokens,
                        u.output_tokens,
                        u.cache_read_tokens,
                        u.cache_write_tokens,
                        u.reasoning_tokens,
                        u.native_cost,
                        u.estimated_cost,
                        u.records
                    );
                }
            })?;
            Ok(exit::OK)
        }
        Command::ContextPack {
            sessions,
            native_sessions,
            logical_session,
            budget_tokens,
            max_pack_bytes,
            redaction,
            include_tool_output,
            include_file_effects: _,
            no_file_effects,
            format,
            out,
            refresh,
            refresh_roots,
        } => {
            if refresh {
                // Refresh is best-effort: a busy vault or a failed ingest
                // still leaves the sessions already ingested usable.
                if let Err(err) =
                    refresh_for_pack(&root, &native_sessions, refresh_roots, lock_timeout)
                {
                    eprintln!(
                        "warn: refresh skipped: {}; building the pack from data already in the vault",
                        render_error(&err)
                    );
                }
            }
            let v = open_existing_reader(&root, lock_timeout)?;
            let mut native_refs = Vec::new();
            for raw in &native_sessions {
                let (provider, native) = native_session_parts(raw)?;
                // `provider:latest` resolves the newest ingested session for that
                // provider (after any `--refresh`), so a caller needn't know the id.
                // The provider is canonical: `claude:latest` reads `claude-code` rows.
                let native = if native == "latest" {
                    match v.latest_native_session(provider)? {
                        Some(native) => native,
                        None => {
                            eprintln!(
                                "no ingested {provider} session to use as 'latest' \
                                 (run `trace-vault sync --root <dir>` once)"
                            );
                            return Ok(exit::NOT_FOUND);
                        }
                    }
                } else {
                    native.to_string()
                };
                native_refs.push(NativeSessionRef {
                    provider: provider.to_string(),
                    native_session_id: native,
                });
            }
            let spec = ContextPackSpec {
                session_ids: sessions,
                native_sessions: native_refs,
                logical_session_id: logical_session,
                budget_tokens,
                max_pack_bytes,
                redaction: match redaction {
                    RedactionArg::Default => PackRedaction::Default,
                    RedactionArg::Strict => PackRedaction::Strict,
                    RedactionArg::None => PackRedaction::None,
                },
                include_tool_output,
                include_file_effects: !no_file_effects,
            };
            let pack = v.build_context_pack(&spec)?;
            if pack.origin.segments.is_empty() {
                eprintln!("no sessions matched the given selectors");
                return Ok(exit::NOT_FOUND);
            }
            let rendered = match format {
                PackFormatArg::Json => serde_json::to_string_pretty(&pack)?,
                PackFormatArg::Markdown => render_pack_markdown(&pack),
            };
            match out {
                Some(path) => {
                    std::fs::write(&path, rendered.as_bytes())
                        .with_context(|| format!("write {}", path.display()))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                    }
                    eprintln!("wrote context pack {} -> {}", pack.pack_id, path.display());
                }
                None => println!("{rendered}"),
            }
            Ok(exit::OK)
        }
        Command::Export {
            out,
            include_raw,
            ndjson_events,
        } => {
            let v = open_existing_reader(&root, lock_timeout)?;
            if ndjson_events {
                let path = out.join("events.ndjson");
                std::fs::create_dir_all(&out)
                    .with_context(|| format!("create {}", out.display()))?;
                let n = v
                    .export_ndjson_events(&path, !include_raw)
                    .with_context(|| format!("export to {}", path.display()))?;
                print_out(
                    json,
                    ndjson,
                    &serde_json::json!({"path": path, "events": n}),
                    || {
                        println!("wrote {n} events to {}", path.display());
                    },
                )?;
            } else {
                let manifest = v
                    .export_bundle(&out, include_raw)
                    .with_context(|| format!("export to {}", out.display()))?;
                print_out(json, ndjson, &manifest, || {
                    println!(
                        "export {} files={} include_raw={include_raw} -> {}",
                        manifest.export_id,
                        manifest.files.len(),
                        out.display()
                    );
                })?;
            }
            Ok(exit::OK)
        }
        Command::Backup { out, include_key } => {
            let v = open_writer(&root, lock_timeout)?;
            let rep = v
                .backup_to(&out, tv_store::ops::BackupOptions { include_key })
                .with_context(|| format!("backup to {}", out.display()))?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "backup {} bytes={} key_included={} -> {}",
                    rep.backup_id,
                    rep.bytes,
                    rep.key_included,
                    rep.path.display()
                );
            })?;
            for w in &rep.warnings {
                eprintln!("warning: {w}");
            }
            Ok(exit::OK)
        }
        Command::Restore { from, to } => {
            if !from.exists() {
                bail!("backup not found: {}", from.display());
            }
            // `--vault` is neither opened nor locked: restore works on a staged
            // copy and the destination only. Its `keys/master.key`, if any, is
            // one of the places an in-vault key is looked for. Each staged raw
            // record is re-parsed by its adapter and must reproduce the
            // canonical rows before the copy is adopted.
            let rep = Vault::restore(&from, &to, Some(&root), |staged| {
                let rep = tv_ingest::reproject_compare(staged)
                    .map_err(tv_store::vault::StoreError::Invalid)?;
                if !rep.ok {
                    return Err(tv_store::vault::StoreError::Invalid(format!(
                        "canonical reproject compare failed: compared={} mismatches={:?}",
                        rep.raw_compared, rep.mismatches
                    )));
                }
                Ok(())
            })?;
            print_out(json, ndjson, &rep, || {
                println!("restored vault to {}", rep.restored_to.display());
                if let Some(from) = &rep.key_copied_from {
                    println!("encryption key copied from {from}");
                }
            })?;
            for w in &rep.warnings {
                eprintln!("warning: {w}");
            }
            Ok(exit::OK)
        }
        Command::Gc { dry_run } => {
            let v = if dry_run {
                open_existing_reader(&root, lock_timeout)?
            } else {
                open_writer(&root, lock_timeout)?
            };
            let rep = v.gc(dry_run)?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "gc dry_run={} blobs_removed={} temp_files_removed={}",
                    rep.dry_run, rep.blobs_removed, rep.temp_files_removed
                );
            })?;
            Ok(exit::OK)
        }
        Command::Retention {
            older_than_days,
            dry_run,
        } => {
            let v = if dry_run {
                open_existing_reader(&root, lock_timeout)?
            } else {
                open_writer(&root, lock_timeout)?
            };
            let rep = v.retention_quarantine(older_than_days, dry_run)?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "retention dry_run={} older_than_days={} raw_excluded={} (payloads kept)",
                    rep.dry_run, rep.older_than_days, rep.raw_excluded
                );
            })?;
            Ok(exit::OK)
        }
        Command::SupportBundle { out } => {
            let v = open_writer(&root, lock_timeout)?;
            let path = v
                .support_bundle(&out)
                .with_context(|| format!("support bundle to {}", out.display()))?;
            print_out(json, ndjson, &serde_json::json!({"path": path}), || {
                println!("support bundle -> {}", path.display());
            })?;
            Ok(exit::OK)
        }
        Command::EncryptKey {
            key_file,
            keychain,
            keychain_service,
            keychain_account,
            status,
            reencrypt,
            dry_run,
        } => {
            if status {
                let v = open_existing_reader(&root, lock_timeout)?;
                let st = v.encryption_status()?;
                print_out(json, ndjson, &st, || {
                    println!("encryption enabled={} key_ok={}", st.enabled, st.key_ok);
                    if let Some(src) = &st.source {
                        println!("key source: {}", src.describe(&root));
                    }
                    if let Some(fp) = &st.key_fingerprint {
                        println!("key fingerprint: {fp}");
                    }
                    if let Some(e) = &st.key_error {
                        println!("key error: {e}");
                    }
                    println!(
                        "plaintext_blobs={} unsealed_raw_records={} sealed_events={}",
                        st.plaintext_blobs, st.unsealed_raw_records, st.sealed_events
                    );
                    for w in &st.warnings {
                        println!("warning: {w}");
                    }
                })?;
                return Ok(if st.enabled && !st.key_ok {
                    exit::INTEGRITY
                } else {
                    exit::OK
                });
            }
            if reencrypt {
                let v = if dry_run {
                    open_existing_reader(&root, lock_timeout)?
                } else {
                    open_writer(&root, lock_timeout)?
                };
                let rep = v.reencrypt(dry_run)?;
                print_out(json, ndjson, &rep, || {
                    println!(
                        "reencrypt dry_run={} blobs_encrypted={} raw_records_sealed={} events_sealed={} tools_sealed={}",
                        rep.dry_run,
                        rep.blobs_encrypted,
                        rep.raw_records_sealed,
                        rep.events_sealed,
                        rep.tools_sealed
                    );
                })?;
                return Ok(exit::OK);
            }
            let v = open_or_init(&root, lock_timeout)?;
            let move_existing = v.encryption_enabled() && (key_file.is_some() || keychain);
            let source = if let Some(path) = key_file {
                tv_store::keys::KeySource::File { path }
            } else if keychain {
                let account = match keychain_account {
                    Some(a) => a,
                    None => std::fs::canonicalize(&root)
                        .unwrap_or_else(|_| root.clone())
                        .display()
                        .to_string(),
                };
                tv_store::keys::KeySource::Keychain {
                    service: keychain_service,
                    account,
                }
            } else {
                tv_store::keys::KeySource::Vault
            };
            if move_existing {
                let rep = v.move_key(source)?;
                print_out(json, ndjson, &rep, || {
                    println!(
                        "encryption key moved to {} (fingerprint {})",
                        rep.key_location, rep.key_fingerprint
                    );
                })?;
                for w in &rep.warnings {
                    eprintln!("warning: {w}");
                }
                return Ok(exit::OK);
            }
            let rep = v.enable_encryption(source)?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "encryption enabled ({}); key {} at {}",
                    rep.algo,
                    if rep.key_created {
                        "created"
                    } else {
                        "adopted"
                    },
                    rep.key_location
                );
                println!("key fingerprint: {}", rep.key_fingerprint);
            })?;
            for w in &rep.warnings {
                eprintln!("warning: {w}");
            }
            Ok(exit::OK)
        }
        Command::Delete {
            raw_record_id,
            source_id,
            expires_in_days,
            dry_run,
        } => {
            let v = if dry_run {
                open_existing_reader(&root, lock_timeout)?
            } else {
                open_writer(&root, lock_timeout)?
            };
            // clap's `target` group makes exactly one of the two present.
            let plan = match (raw_record_id.as_deref(), source_id.as_deref()) {
                (Some(rid), _) => v
                    .delete_by_provenance_with_opts(rid, dry_run, expires_in_days)
                    .map_err(|err| match err {
                        StoreError::NotFound(_) => anyhow::anyhow!(
                            "no raw record {rid} in this vault; \
                             `trace-vault --json lineage <session>` lists each event's raw_record_id"
                        ),
                        other => other.into(),
                    })?,
                (None, Some(sid)) => v
                    .delete_by_source(sid, dry_run, expires_in_days)
                    .map_err(|err| match err {
                        StoreError::NotFound(_) => anyhow::anyhow!(
                            "no source {sid} in this vault; \
                             `trace-vault sessions` lists each session's source_id"
                        ),
                        other => other.into(),
                    })?,
                (None, None) => bail!("give --raw-record-id or --source-id"),
            };
            let pretty = serde_json::to_string_pretty(&plan)?;
            print_out(json, ndjson, &plan, || println!("{pretty}"))?;
            // Blob removal still pending or failed is a warning: the
            // database rows are redacted, and `deletion_state` says which.
            let state = plan
                .get("deletion_state")
                .and_then(|x| x.as_str())
                .unwrap_or("completed");
            Ok(if dry_run || state == "completed" {
                exit::OK
            } else {
                exit::PARTIAL
            })
        }
        Command::Tombstones { purge_expired } => {
            let v = if purge_expired {
                open_writer(&root, lock_timeout)?
            } else {
                open_existing_reader(&root, lock_timeout)?
            };
            let purged = if purge_expired {
                v.purge_expired_tombstones()?
            } else {
                0
            };
            let rows = v.list_tombstones()?;
            let payload = serde_json::json!({
                "purged_expired": purged,
                "tombstones": rows,
            });
            print_out(json, ndjson, &payload, || {
                if purged > 0 {
                    println!("purged_expired={purged}");
                }
                if rows.is_empty() {
                    println!("(no tombstones)");
                }
                for r in &rows {
                    println!("{}", r);
                }
            })?;
            Ok(exit::OK)
        }
        Command::Completions { shell } => {
            // Deterministic minimal completion scripts (no clap_complete dep)
            match shell {
                ShellKind::Bash => {
                    println!("{}", include_str!("../completions/trace-vault.bash"));
                }
                ShellKind::Zsh => {
                    println!("{}", include_str!("../completions/trace-vault.zsh"));
                }
                ShellKind::Fish => {
                    println!("{}", include_str!("../completions/trace-vault.fish"));
                }
            }
            Ok(exit::OK)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{native_session_parts, Cli};
    use clap::CommandFactory;

    /// `--help` says what every subcommand, option and positional does.
    #[test]
    fn every_command_and_argument_has_help() {
        let mut cli = Cli::command();
        cli.build();
        let mut missing = Vec::new();
        for cmd in cli.get_subcommands().filter(|c| c.get_name() != "help") {
            if cmd.get_about().is_none() {
                missing.push(cmd.get_name().to_string());
            }
            for arg in cmd.get_arguments() {
                if arg.get_help().is_none() && !matches!(arg.get_id().as_str(), "help" | "version")
                {
                    missing.push(format!("{} {}", cmd.get_name(), arg.get_id()));
                }
            }
        }
        assert!(missing.is_empty(), "no help text: {missing:?}");
    }

    #[test]
    fn native_session_selectors_use_the_canonical_provider() {
        assert_eq!(
            native_session_parts("claude:latest").unwrap(),
            ("claude-code", "latest")
        );
        assert_eq!(
            native_session_parts("claude-code:abc").unwrap(),
            ("claude-code", "abc")
        );
        assert_eq!(
            native_session_parts("opencode2:abc").unwrap(),
            ("opencode", "abc")
        );
        assert_eq!(native_session_parts("pi:abc").unwrap(), ("pi", "abc"));
        assert!(native_session_parts("claude").is_err());
        assert!(native_session_parts("claude:").is_err());
    }
}
