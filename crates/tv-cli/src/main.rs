use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tv_adapters::conformance;
use tv_adapters::registry;
use tv_ingest::{discover_sources, ingest, IngestConfig};
use tv_store::Vault;

#[derive(Parser, Debug)]
#[command(
    name = "trace-vault",
    version,
    about = "Local-first lossless agent trace warehouse (pre-release M1 core)"
)]
struct Cli {
    /// Vault directory (default: ~/.trace-vault)
    #[arg(long, global = true, env = "TRACE_VAULT_DIR")]
    vault: Option<PathBuf>,

    /// Emit machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create an empty vault
    Init,
    /// Show vault status
    Status,
    /// Discover trace sources under roots
    Discover {
        /// Roots to scan (repeatable)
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
    },
    /// Verify raw/canonical integrity
    Verify,
    /// Doctor: basic health + adapter matrix
    Doctor,
    /// Run adapter conformance suite (reference)
    Conformance,
    /// List adapter capability manifests
    Adapters,
}

fn default_vault() -> PathBuf {
    if let Some(b) = directories::BaseDirs::new() {
        return b.home_dir().join(".trace-vault");
    }
    PathBuf::from(".trace-vault")
}

fn vault_path(cli: &Cli) -> PathBuf {
    cli.vault.clone().unwrap_or_else(default_vault)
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
    let root = vault_path(&cli);

    match cli.cmd {
        Command::Init => {
            let v = Vault::init(&root).context("init vault")?;
            let status = v.status()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                println!("initialized vault at {}", status.root.display());
                println!(
                    "contract={} schema_user_version={}",
                    status.contract_version, status.schema_user_version
                );
            }
            Ok(0)
        }
        Command::Status => {
            let v = Vault::open(&root).context("open vault (run init first)")?;
            let status = v.status()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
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
                if let Some(r) = status.last_run_id {
                    println!(
                        "last_run={} state={}",
                        r,
                        status.last_run_state.unwrap_or_default()
                    );
                }
            }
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
            let report = discover_sources(&cfg);
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "installation": report.installation,
                        "results": report.results,
                    }))?
                );
            } else {
                println!("installation {}", report.installation.id);
                for r in report.results {
                    let path = r
                        .source
                        .as_ref()
                        .map(|s| s.path.display().to_string())
                        .unwrap_or_else(|| "-".into());
                    println!("{:?} {} — {}", r.decision, path, r.reason);
                }
            }
            Ok(0)
        }
        Command::Ingest {
            roots,
            provider,
            batch_size,
            fail_fast,
            force_rescan,
        } => {
            let mut v = Vault::open(&root).or_else(|_| Vault::init(&root))?;
            let mut cfg = IngestConfig {
                roots,
                batch_size,
                fail_fast,
                force_rescan,
                ..IngestConfig::default()
            };
            if !provider.is_empty() {
                cfg.providers = Some(provider);
            }
            let out = ingest(&mut v, &cfg).map_err(|e| anyhow::anyhow!(e))?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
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
                for e in &out.errors {
                    eprintln!("warn: {e}");
                }
            }
            Ok(if out.errors.is_empty() { 0 } else { 2 })
        }
        Command::Verify => {
            let v = Vault::open(&root)?;
            let report = v.verify()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "ok={} raw={} quarantine={} fk_violations={}",
                    report.ok,
                    report.raw_count,
                    report.quarantine_count,
                    report.foreign_key_violations
                );
                for n in report.notes {
                    println!("note: {n}");
                }
            }
            Ok(if report.ok { 0 } else { 3 })
        }
        Command::Doctor => {
            let mut notes = vec![];
            match Vault::open(&root) {
                Ok(v) => {
                    let s = v.status()?;
                    notes.push(format!("vault_ok root={}", s.root.display()));
                    let rep = v.verify()?;
                    notes.push(format!("verify_ok={}", rep.ok));
                }
                Err(e) => notes.push(format!("vault_missing_or_locked: {e}")),
            }
            let manifests = registry::list_manifests();
            notes.push(format!("adapters={}", manifests.len()));
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "notes": notes,
                        "adapters": manifests,
                    }))?
                );
            } else {
                for n in notes {
                    println!("{n}");
                }
                for m in manifests {
                    println!(
                        "adapter {} provider={} parser={}",
                        m.name, m.provider, m.parser_version
                    );
                }
            }
            Ok(0)
        }
        Command::Conformance => {
            let report = conformance::run_reference_suite();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("adapter={} passed={}", report.adapter, report.passed);
                for c in &report.cases {
                    println!(
                        "  {} {} — {}",
                        if c.ok { "PASS" } else { "FAIL" },
                        c.name,
                        c.detail
                    );
                }
            }
            Ok(if report.passed { 0 } else { 4 })
        }
        Command::Adapters => {
            let manifests = registry::list_manifests();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&manifests)?);
            } else {
                for m in manifests {
                    println!("{} ({})", m.name, m.provider);
                }
            }
            Ok(0)
        }
    }
}

#[allow(dead_code)]
fn _bail() -> Result<()> {
    bail!("x")
}
