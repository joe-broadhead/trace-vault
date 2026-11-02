use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use tv_adapters::conformance;
use tv_adapters::registry;
use tv_domain::context_pack::{
    ContextPack, ContextPackSpec, NativeSessionRef, PackRedaction, TurnTrust,
};
use tv_ingest::{bind_dsh_roots, discover_sources, ingest, IngestConfig};
use tv_store::Vault;

mod enroll;

#[derive(Parser, Debug)]
#[command(
    name = "trace-vault",
    version,
    about = "Private, read-only agent trace warehouse (M3 product surface)"
)]
struct Cli {
    /// Vault directory (default: ~/.trace-vault)
    #[arg(long, global = true, env = "TRACE_VAULT_DIR")]
    vault: Option<PathBuf>,

    /// Emit machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    /// Emit NDJSON (where supported)
    #[arg(long, global = true)]
    ndjson: bool,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create an empty vault
    Init,
    /// Show or set vault configuration
    Config {
        #[arg(long)]
        set: Option<String>,
        #[arg(long)]
        value: Option<String>,
        #[arg(long)]
        get: Option<String>,
    },
    /// Show vault status
    Status,
    /// Discover trace sources under roots
    Discover {
        #[arg(long = "root", required = true)]
        roots: Vec<PathBuf>,
        #[arg(long)]
        provider: Vec<String>,
    },
    /// Ingest discovered sources
    Ingest {
        #[arg(long = "root", required = true)]
        roots: Vec<PathBuf>,
        #[arg(long)]
        provider: Vec<String>,
        #[arg(long, default_value_t = 64)]
        batch_size: usize,
        #[arg(long)]
        fail_fast: bool,
        #[arg(long)]
        force_rescan: bool,
        /// Rebuild derived projections after ingest
        #[arg(long, default_value_t = true)]
        rebuild: bool,
    },
    /// Incrementally re-ingest roots this vault already tracks.
    /// Cursors mean only new or changed data is read. Pass `--root` to track
    /// a store this vault has not ingested before.
    Sync {
        /// Explicit roots. When omitted, only roots already stored on the vault.
        /// With `--enrolled`, each path must already be in that set and is not recorded.
        #[arg(long = "root")]
        roots: Vec<PathBuf>,
        #[arg(long)]
        provider: Vec<String>,
        #[arg(long, default_value_t = 64)]
        batch_size: usize,
        /// Re-resolve `enrollment.json` and ingest without recording roots.
        #[arg(long)]
        enrolled: bool,
    },
    /// Continuously ingest the roots this vault tracks (foreground; **not** a
    /// daemon). Ctrl-C stops it. Each pass is incremental, so it is cheap.
    Watch {
        /// Explicit roots; when omitted, the roots this vault already tracks.
        #[arg(long = "root")]
        roots: Vec<PathBuf>,
        #[arg(long)]
        provider: Vec<String>,
        /// Seconds between incremental passes.
        #[arg(long, default_value_t = 5)]
        interval_secs: u64,
        /// Run one pass and exit (useful for scripts and tests).
        #[arg(long)]
        once: bool,
        #[arg(long, default_value_t = 64)]
        batch_size: usize,
    },
    /// Preview harness roots on this machine. `--commit` ingests them and
    /// writes enrollment policy, then installs a user scheduler unit unless
    /// `--no-supervisor` is set or the host is Windows.
    Enroll {
        /// Ingest resolved roots and write `enrollment.json`. Without this, preview only.
        #[arg(long)]
        commit: bool,
        /// Preview only. Wins over `--commit`.
        #[arg(long)]
        dry_run: bool,
        /// Also resolve the four harness-relay bot stores. Default is desktop roots only.
        #[arg(long)]
        include_bots: bool,
        /// Provider to enroll. Repeatable. `claude` is stored as `claude-code`.
        #[arg(long = "provider")]
        providers: Vec<String>,
        /// Extra root to enroll. Repeatable. Refused when missing, or when it
        /// is the home directory or the filesystem root.
        #[arg(long = "root")]
        roots: Vec<PathBuf>,
        /// Resolved path to leave out of the enrolled set. Repeatable.
        #[arg(long = "exclude-root")]
        exclude_roots: Vec<PathBuf>,
        /// Supervisor interval in seconds. Default 60. Minimum 15.
        /// This is the launchd or systemd period. It is not per provider.
        #[arg(long, default_value_t = 60)]
        interval_secs: u64,
        /// Extra interval for one provider, as `provider=seconds`. Repeatable.
        /// Minimum 15. `sync --enrolled` skips that provider until the interval
        /// has elapsed. The unit still fires at `--interval-secs`.
        #[arg(long = "provider-interval")]
        provider_intervals: Vec<String>,
        /// Do not install a supervisor.
        #[arg(long)]
        no_supervisor: bool,
    },
    /// Print enrollment policy and the roots it resolves to now.
    Enrollment,
    /// Delete enrollment policy and a recorded supervisor unit.
    /// Does not delete vault evidence.
    Unenroll,
    /// Verify raw/canonical integrity (read-only; exit 0 clean, 2 warnings, 3 integrity fail)
    Verify,
    /// Doctor: health + adapter matrix
    Doctor,
    /// Run adapter conformance suite
    Conformance,
    /// List adapter capability manifests
    Adapters,
    /// Rebuild derived projections (turns, FTS, lineage helpers)
    Rebuild {
        #[arg(long)]
        dry_run: bool,
    },
    /// Full-text search over redacted documents
    Search {
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// List sessions
    Sessions {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Show one session
    Session { id: String },
    /// Show lineage graph for a session
    Lineage { session_id: String },
    /// List repositories
    Repositories {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// List file effects
    Files {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Usage / cost summary
    Usage,
    /// Emit a bounded, deterministic Context Pack for cross-harness handoff
    ContextPack {
        /// Vault session id or native session id (repeatable)
        #[arg(long = "session")]
        sessions: Vec<String>,
        /// Origin session as `provider:native_session_id` (repeatable)
        #[arg(long = "native-session")]
        native_sessions: Vec<String>,
        /// Resolve every session tagged with this logical session id
        #[arg(long)]
        logical_session: Option<String>,
        /// Soft token budget; every drop is recorded in the pack
        #[arg(long, default_value_t = 12000)]
        budget_tokens: usize,
        /// Hard serialized-size cap in bytes
        #[arg(long, default_value_t = 262144)]
        max_pack_bytes: usize,
        #[arg(long, value_enum, default_value = "default")]
        redaction: RedactionArg,
        /// Include tool output as untrusted turns (default: excluded)
        #[arg(long, default_value_t = false)]
        include_tool_output: bool,
        /// Include derived file effects / repositories / tools
        #[arg(long, default_value_t = true)]
        include_file_effects: bool,
        #[arg(long, value_enum, default_value = "json")]
        format: PackFormatArg,
        /// Write to a file instead of stdout
        #[arg(long)]
        out: Option<PathBuf>,
        /// Ingest the origin providers' default stores, plus roots this vault
        /// already tracks, before building the pack. With `--refresh-root`,
        /// only those roots are read.
        #[arg(long, default_value_t = false)]
        refresh: bool,
        /// Root(s) to refresh from; repeatable. Only used with `--refresh`.
        #[arg(long = "refresh-root")]
        refresh_roots: Vec<PathBuf>,
    },
    /// Export evidence bundle
    Export {
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        include_raw: bool,
        #[arg(long)]
        ndjson_events: bool,
    },
    /// Backup vault database and blobs. The encryption key is not copied
    /// unless --include-key is given; back it up separately.
    Backup {
        #[arg(long)]
        out: PathBuf,
        /// Copy the encryption key into the backup (keys-<id>/master.key)
        #[arg(long)]
        include_key: bool,
    },
    /// Restore a backup into a vault directory. An existing directory is moved
    /// aside and kept, never deleted.
    Restore {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
    },
    /// Garbage-collect unreferenced blobs
    Gc {
        #[arg(long)]
        dry_run: bool,
    },
    /// Retention policy for old quarantine rows
    Retention {
        #[arg(long, default_value_t = 90)]
        older_than_days: u64,
        #[arg(long)]
        dry_run: bool,
    },
    /// Print shell completions
    Completions {
        #[arg(value_enum)]
        shell: ShellKind,
    },
    /// Generate a redacted support bundle (no raw payloads)
    SupportBundle {
        #[arg(long)]
        out: PathBuf,
    },
    /// Enable at-rest encryption of oversized records, or inspect / migrate it.
    /// Without --key-file or --keychain the key is kept in keys/master.key
    /// inside the vault. On a vault that is already encrypted, --key-file or
    /// --keychain moves the existing key there.
    EncryptKey {
        /// Keep the key in this file: an absolute path outside the vault.
        /// An existing key file is adopted; otherwise a new key is written (0600).
        #[arg(long, conflicts_with_all = ["keychain", "status", "reencrypt"])]
        key_file: Option<PathBuf>,
        /// Keep the key in the macOS login keychain (read with /usr/bin/security)
        #[arg(long, conflicts_with_all = ["status", "reencrypt"])]
        keychain: bool,
        /// Keychain service name for --keychain
        #[arg(long, requires = "keychain", default_value = tv_store::keys::DEFAULT_KEYCHAIN_SERVICE)]
        keychain_service: String,
        /// Keychain account name for --keychain (default: the vault path)
        #[arg(long, requires = "keychain")]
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
    /// Delete by provenance (tombstone; native sources untouched)
    Delete {
        /// Raw record id (mutually exclusive with --source-id)
        #[arg(long)]
        raw_record_id: Option<String>,
        /// Delete all raw records for a source object id
        #[arg(long)]
        source_id: Option<String>,
        /// Optional tombstone auto-expiry in days (omit = permanent until force_rescan/lift)
        #[arg(long)]
        expires_in_days: Option<u64>,
        #[arg(long)]
        dry_run: bool,
    },
    /// List tombstones (includes active/expired)
    Tombstones {
        /// Remove expired tombstones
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

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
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
    if let Some(b) = directories::BaseDirs::new() {
        return b.home_dir().join(".trace-vault");
    }
    PathBuf::from(".trace-vault")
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
        println!("{}", serde_json::to_string(value)?);
    } else {
        human();
    }
    Ok(())
}

fn open_or_init(root: &Path) -> Result<Vault> {
    Ok(Vault::open(root).or_else(|_| Vault::init(root))?)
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
    let mut v = open_or_init(root)?;
    let mut cfg = IngestConfig {
        roots,
        batch_size,
        fail_fast: opts.fail_fast,
        force_rescan: opts.force_rescan,
        record_roots: opts.record_roots,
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
            0
        } else {
            2
        },
        out.stats.inserted,
    ))
}

/// Roots for `sync`/`watch`: the explicit `--root`s, else the roots this vault
/// already tracks (`None` means the vault tracks nothing yet, so the caller can
/// guide instead of walking a store the user never opted into).
fn resolve_sync_roots(root: &Path, explicit: Vec<PathBuf>) -> Result<Option<Vec<PathBuf>>> {
    if !explicit.is_empty() {
        return Ok(Some(explicit));
    }
    let v = open_or_init(root)?;
    let known = v.known_roots()?;
    Ok(if known.is_empty() { None } else { Some(known) })
}

fn main() {
    let code = match run() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    };
    std::process::exit(code);
}

fn run() -> Result<i32> {
    let cli = Cli::parse();
    let root = cli.vault.unwrap_or_else(default_vault);
    let json = cli.json;
    let ndjson = cli.ndjson;

    match cli.cmd {
        Command::Init => {
            let v = Vault::init(&root).context("init vault")?;
            let status = v.status()?;
            print_out(json, ndjson, &status, || {
                println!("initialized vault at {}", status.root.display());
                println!(
                    "contract={} schema_user_version={}",
                    status.contract_version, status.schema_user_version
                );
            })?;
            Ok(0)
        }
        Command::Config { set, value, get } => {
            let v = open_or_init(&root)?;
            if let Some(k) = set {
                let val = value.context("--value required with --set")?;
                v.set_config(&k, &val)?;
                print_out(
                    json,
                    ndjson,
                    &serde_json::json!({"set": k, "value": val}),
                    || {
                        println!("set {k}={val}");
                    },
                )?;
                return Ok(0);
            }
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
                return Ok(0);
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
            Ok(0)
        }
        Command::Status => {
            let v = Vault::open(&root).context("open vault (run init first)")?;
            let status = v.status()?;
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
            Ok(0)
        }
        Command::Discover { roots, provider } => {
            let mut cfg = IngestConfig {
                roots,
                ..IngestConfig::default()
            };
            if !provider.is_empty() {
                cfg.providers = Some(provider);
            }
            bind_dsh_roots(&mut cfg, None);
            // Optional exclusion policy from vault config when vault exists.
            if let Ok(v) = Vault::open(&root) {
                apply_vault_exclusions(&v, &mut cfg);
            }
            let report = discover_sources(&cfg);
            let payload = serde_json::json!({
                "installation": report.installation,
                "results": report.results,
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
            })?;
            Ok(0)
        }
        Command::Ingest {
            roots,
            provider,
            batch_size,
            fail_fast,
            force_rescan,
            rebuild,
        } => run_ingest(
            &root,
            roots,
            provider,
            batch_size,
            RunIngestOpts {
                fail_fast,
                force_rescan,
                rebuild,
                json,
                ndjson,
                ..Default::default()
            },
        )
        .map(|(code, _)| code),
        Command::Sync {
            roots,
            provider,
            batch_size,
            enrolled,
        } => {
            if enrolled {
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
                    },
                );
            }
            let Some(roots) = resolve_sync_roots(&root, roots)? else {
                eprintln!(
                    "nothing tracked yet; run `trace-vault ingest --root <dir>` once \
                     (or `sync --root <dir>`), then `sync` keeps it fresh"
                );
                return Ok(0);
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
        } => {
            if interval_secs == 0 {
                bail!("--interval-secs must be at least 1");
            }
            let Some(roots) = resolve_sync_roots(&root, roots)? else {
                eprintln!(
                    "nothing tracked yet; run `trace-vault ingest --root <dir>` once \
                     (or `watch --root <dir>`), then `watch` keeps it fresh"
                );
                return Ok(0);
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
                let (code, _) = run_ingest(
                    &root,
                    roots.clone(),
                    provider.clone(),
                    batch_size,
                    RunIngestOpts {
                        rebuild: true,
                        rebuild_if_changed: true,
                        quiet: true,
                        ..Default::default()
                    },
                )?;
                if once {
                    return Ok(code);
                }
                std::thread::sleep(std::time::Duration::from_secs(interval_secs));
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
                },
                json,
                ndjson,
            )
        }
        Command::Enrollment => {
            let home = enroll::current_home()?;
            enroll::command_show(&home, &root, json, ndjson)
        }
        Command::Unenroll => enroll::command_unenroll(&root),
        Command::Verify => {
            let v = Vault::open(&root)?;
            let report = v.verify()?;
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
                3
            } else if incompleteness {
                2
            } else {
                0
            })
        }
        Command::Doctor => {
            let mut notes = vec![];
            match Vault::open(&root) {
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
                Err(e) => notes.push(format!("vault_missing_or_locked: {e}")),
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
            Ok(0)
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
            Ok(if report.passed { 0 } else { 4 })
        }
        Command::Adapters => {
            let manifests = registry::list_manifests();
            print_out(json, ndjson, &manifests, || {
                for m in &manifests {
                    println!("{} ({})", m.name, m.provider);
                }
            })?;
            Ok(0)
        }
        Command::Rebuild { dry_run } => {
            let v = Vault::open(&root)?;
            if dry_run {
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
                return Ok(0);
            }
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
            Ok(0)
        }
        Command::Search { query, limit } => {
            let v = Vault::open(&root)?;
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
            Ok(0)
        }
        Command::Sessions { limit } => {
            let v = Vault::open(&root)?;
            let rows = v.list_sessions(limit)?;
            print_out(json, ndjson, &rows, || {
                for s in &rows {
                    println!(
                        "{} provider={} events={} turns={} native={:?} source={}",
                        s.id,
                        s.provider,
                        s.event_count,
                        s.turn_count,
                        s.native_session_id,
                        s.source_path.as_deref().unwrap_or("-")
                    );
                }
            })?;
            Ok(0)
        }
        Command::Session { id } => {
            let v = Vault::open(&root)?;
            let row = v.get_session(&id)?;
            match row {
                Some(s) => {
                    print_out(json, ndjson, &s, || {
                        println!("{}", serde_json::to_string_pretty(&s).unwrap());
                    })?;
                    Ok(0)
                }
                None => {
                    eprintln!("session not found: {id}");
                    Ok(5)
                }
            }
        }
        Command::Lineage { session_id } => {
            let v = Vault::open(&root)?;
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
            Ok(0)
        }
        Command::Repositories { limit } => {
            let v = Vault::open(&root)?;
            let rows = v.list_repositories(limit)?;
            print_out(json, ndjson, &rows, || {
                for r in &rows {
                    println!("{}", serde_json::to_string(r).unwrap());
                }
            })?;
            Ok(0)
        }
        Command::Files { limit } => {
            let v = Vault::open(&root)?;
            let rows = v.list_file_effects(limit)?;
            print_out(json, ndjson, &rows, || {
                for r in &rows {
                    println!("{}", serde_json::to_string(r).unwrap());
                }
            })?;
            Ok(0)
        }
        Command::Usage => {
            let v = Vault::open(&root)?;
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
                // Surface pricing confidence / provisional conversion (audit re-P0).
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
            Ok(0)
        }
        Command::ContextPack {
            sessions,
            native_sessions,
            logical_session,
            budget_tokens,
            max_pack_bytes,
            redaction,
            include_tool_output,
            include_file_effects,
            format,
            out,
            refresh,
            refresh_roots,
        } => {
            if refresh {
                // Ingest only: a Context Pack reads canonical events, so it
                // does not need the global derived rebuild (which scans
                // every event — seconds to minutes on a large vault). Derived
                // projections are refreshed by `sync`/`watch`/`rebuild`.
                let quiet = RunIngestOpts {
                    quiet: true,
                    ..Default::default()
                };
                if !refresh_roots.is_empty() {
                    // `--refresh-root` is the entire set. The origin provider
                    // is not forced onto it: the operator named these paths.
                    let _ = run_ingest(&root, refresh_roots, Vec::new(), 64, quiet)?;
                } else {
                    // Drop the vault before ingest so this pass does not hold
                    // vault.lock across the refresh.
                    let known = {
                        let vv = open_or_init(&root)?;
                        vv.known_roots()?
                    };
                    // Force each origin only onto that provider's own stores.
                    // An absolute OpenClaw `state_dir` does not contain the
                    // word "openclaw", so a union with an empty provider list
                    // would classify it as reference. Tracked roots stay
                    // unforced.
                    let mut covered = Vec::new();
                    if let Some(home) = home_dir() {
                        for provider in origin_providers(&native_sessions) {
                            let fresh: Vec<PathBuf> =
                                tv_ingest::refresh_roots(&home, &[provider.as_str()], &[])
                                    .into_iter()
                                    .filter(|path| {
                                        !covered.iter().any(|have: &PathBuf| have == path)
                                    })
                                    .collect();
                            if fresh.is_empty() {
                                continue;
                            }
                            covered.extend(fresh.iter().cloned());
                            let _ = run_ingest(
                                &root,
                                fresh,
                                vec![provider],
                                64,
                                RunIngestOpts {
                                    quiet: true,
                                    ..Default::default()
                                },
                            )?;
                        }
                    }
                    let rest: Vec<PathBuf> = known
                        .into_iter()
                        .filter(|path| path.exists() && !covered.iter().any(|have| have == path))
                        .collect();
                    if !rest.is_empty() {
                        let _ = run_ingest(
                            &root,
                            rest,
                            Vec::new(),
                            64,
                            RunIngestOpts {
                                quiet: true,
                                ..Default::default()
                            },
                        )?;
                    }
                }
            }
            let v = Vault::open(&root)?;
            let mut native_refs = Vec::new();
            for raw in &native_sessions {
                let (provider, native) = native_session_parts(raw)?;
                // `provider:latest` resolves the newest ingested session for that
                // provider (after any `--refresh`), so a caller needn't know the id.
                // The provider is canonical: `claude:latest` reads `claude-code` rows.
                let native = if native == "latest" {
                    v.latest_native_session(provider)?.ok_or_else(|| {
                        anyhow::anyhow!(
                            "no ingested {provider} session to use as 'latest' \
                                 (run `trace-vault sync --root <dir>` once)"
                        )
                    })?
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
                include_file_effects,
            };
            let pack = v.build_context_pack(&spec)?;
            if pack.origin.segments.is_empty() {
                eprintln!("no sessions matched the given selectors");
                return Ok(5);
            }
            let rendered = match format {
                PackFormatArg::Json => serde_json::to_string_pretty(&pack)?,
                PackFormatArg::Markdown => render_pack_markdown(&pack),
            };
            match out {
                Some(path) => {
                    std::fs::write(&path, rendered.as_bytes())?;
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
            Ok(0)
        }
        Command::Export {
            out,
            include_raw,
            ndjson_events,
        } => {
            let v = Vault::open(&root)?;
            if ndjson_events {
                let path = out.join("events.ndjson");
                std::fs::create_dir_all(&out)?;
                let n = v.export_ndjson_events(&path, !include_raw)?;
                print_out(
                    json,
                    ndjson,
                    &serde_json::json!({"path": path, "events": n}),
                    || {
                        println!("wrote {n} events to {}", path.display());
                    },
                )?;
            } else {
                let manifest = v.export_bundle(&out, include_raw)?;
                print_out(json, ndjson, &manifest, || {
                    println!(
                        "export {} files={} include_raw={include_raw} -> {}",
                        manifest.export_id,
                        manifest.files.len(),
                        out.display()
                    );
                })?;
            }
            Ok(0)
        }
        Command::Backup { out, include_key } => {
            let v = Vault::open(&root)?;
            let rep = v.backup_to(&out, tv_store::ops::BackupOptions { include_key })?;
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
            Ok(0)
        }
        Command::Restore { from, to } => {
            if !from.exists() {
                bail!("backup not found: {}", from.display());
            }
            let helper = if root.exists() {
                Vault::open(&root)?
            } else {
                Vault::init(&root)?
            };
            // Adapter reproject compare against sealed raw before adopt (audit re-P0-3).
            let rep = helper.restore_from_with_reproject(&from, &to, |staged| {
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
            Ok(0)
        }
        Command::Gc { dry_run } => {
            let v = Vault::open(&root)?;
            let rep = v.gc(dry_run)?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "gc dry_run={} blobs_removed={} temp_files_removed={}",
                    rep.dry_run, rep.blobs_removed, rep.temp_files_removed
                );
            })?;
            Ok(0)
        }
        Command::Retention {
            older_than_days,
            dry_run,
        } => {
            let v = Vault::open(&root)?;
            let rep = v.retention_quarantine(older_than_days, dry_run)?;
            print_out(json, ndjson, &rep, || {
                println!(
                    "retention dry_run={} older_than_days={} raw_excluded={} (payloads kept)",
                    rep.dry_run, rep.older_than_days, rep.raw_excluded
                );
            })?;
            Ok(0)
        }
        Command::SupportBundle { out } => {
            let v = Vault::open(&root)?;
            let path = v.support_bundle(&out)?;
            print_out(json, ndjson, &serde_json::json!({"path": path}), || {
                println!("support bundle -> {}", path.display());
            })?;
            Ok(0)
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
                let v = Vault::open(&root)?;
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
                return Ok(if st.enabled && !st.key_ok { 3 } else { 0 });
            }
            if reencrypt {
                let v = Vault::open(&root)?;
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
                return Ok(0);
            }
            let v = open_or_init(&root)?;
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
                return Ok(0);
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
            Ok(0)
        }
        Command::Delete {
            raw_record_id,
            source_id,
            expires_in_days,
            dry_run,
        } => {
            let v = Vault::open(&root)?;
            let plan = match (raw_record_id.as_deref(), source_id.as_deref()) {
                (Some(rid), None) => {
                    v.delete_by_provenance_with_opts(rid, dry_run, expires_in_days)?
                }
                (None, Some(sid)) => v.delete_by_source(sid, dry_run, expires_in_days)?,
                (Some(_), Some(_)) => {
                    bail!("pass either --raw-record-id or --source-id, not both")
                }
                (None, None) => bail!("require --raw-record-id or --source-id"),
            };
            print_out(json, ndjson, &plan, || {
                println!("{}", serde_json::to_string_pretty(&plan).unwrap());
            })?;
            // Non-zero when blob outbox still pending/failed (audit re-P0-5).
            let state = plan
                .get("deletion_state")
                .and_then(|x| x.as_str())
                .unwrap_or("completed");
            if dry_run || state == "completed" {
                Ok(0)
            } else if state == "failed" {
                Ok(2)
            } else {
                Ok(3) // pending
            }
        }
        Command::Tombstones { purge_expired } => {
            let v = Vault::open(&root)?;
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
            Ok(0)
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
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::native_session_parts;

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
