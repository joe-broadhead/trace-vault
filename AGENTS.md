# AGENTS.md

Guidance for coding agents working in this repository. The product vision lives
in [`docs/concepts/vision.md`](docs/concepts/vision.md); this file is the
day-to-day development contract.

## What this is

`trace-vault` is a **local, read-only evidence vault for coding-agent session
traces**. It points at agent session directories, ingests supported native
stores (JSONL and SQLite) without modifying them, and builds a private SQLite
vault with exact provenance, canonical sessions/events/tools, and rebuildable
derived projections (turns, lineage, usage, FTS).

It is **not** an agent harness, a model runtime, a RAG/vector store, a native
replay UI, a hosted service, or a billing system. It is the evidence plane.

## Layout

```text
crates/tv-domain/     # pure contracts: IDs, hashing, canonical/raw/source types, Context Pack
crates/tv-adapters/   # per-provider adapters + registry + conformance
crates/tv-ingest/     # discovery, JSONL cursors, SQLite snapshots, pipeline
crates/tv-store/      # SQLite schema/migrations, Vault commit engine, verify, export, security
crates/tv-cli/        # clap CLI only (no business logic)
docs/                 # MkDocs site source (see mkdocs.yml)
fixtures/providers/   # synthetic, committed conformance fixtures
scripts/              # gates, drills and release tooling
```

Dependency direction: `tv-domain` ← `tv-store`/`tv-adapters` ← `tv-ingest` ← `tv-cli`
(`scripts/check_deps.sh` enforces it).

## Non-negotiable invariants

1. **Read-only collection.** Never write to a native provider file or DB. SQLite
   is read via a snapshot, never the live file.
2. **Zero silent drops.** Every observed record ends in an explicit state:
   complete / partial / unknown / excluded / quarantined / failed. Verify counts them.
3. **Exact provenance.** Raw bytes + content hash + coordinates are append-only.
   Only audited operator actions (`delete`, `retention`, `ingest --force-rescan`,
   `encrypt-key --reencrypt`) change them.
4. **Deterministic identities.** IDs come from canonical encodings; derived layers
   must be rebuildable and byte-stable.
5. **Copies are not unique executions.** Distinguish occurrences from unique content.
6. **Privacy by default.** Owner-only FS modes, redacted FTS, no telemetry, support
   bundles exclude raw payloads.
7. **Fail closed.** Encryption without a matching key, path escape, verify hard
   failures, and restore adoption gates all refuse rather than guess.
8. **No resident process.** Collection runs when a command runs; `enroll --commit`
   optionally installs an OS-scheduled job that runs `sync --enrolled` and exits.

## Commands

`make ci` and `just ci` run the same gate:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
./scripts/version_check.sh
./scripts/check_action_pins.sh
./scripts/check_deps.sh
./scripts/test-release-tooling.sh
./scripts/smoke.sh                    # init, ingest fixtures, verify, conformance, support bundle, rebuild
./scripts/regression-jsonl-rewrite.sh
cargo deny check licenses bans sources advisories
```

`make docs` runs `mkdocs build --strict`; run it when `docs/`, `mkdocs.yml` or
a root page the site includes changes. `make conformance` runs the adapter
suites alone. More in [`docs/contributing/development.md`](docs/contributing/development.md).

## Development rules

- Keep provider behavior behind the `Adapter` trait (`crates/tv-adapters/src/sdk.rs`).
  Adapters emit envelopes + emissions; only `Vault::commit_batch_with_opts` writes tables.
- A new schema change is a **new migration** appended to `MIGRATION_V*`; never edit a
  shipped one. Opening a newer `user_version` fails closed.
- Read-only commands open the vault with `Vault::open_read_only` and take no lock;
  only writers take `vault.lock` (ADR 0013).
- Derived tables are disposable: wipe + rebuild must reproduce them from raw/canonical.
- Every quarantined/unknown/failed record must be visible in `verify`, never swallowed.
- Docs must not describe behavior that does not exist. A change to a command,
  flag, exit code or `TRACE_VAULT_*` variable updates `docs/reference/` in the
  same commit; `crates/tv-cli/src/docs_drift.rs` fails otherwise.

## Adding a provider

1. Implement `Adapter` in its own module under `crates/tv-adapters/src/providers/`.
2. Declare it in `providers/mod.rs` and register it in `registry.rs`.
3. Teach discovery where it lives: its store directory in `STORE_MARKERS`
   (`crates/tv-ingest/src/discover.rs`), and its session directory (not its
   whole home) and class in `CONVENTIONAL` (`crates/tv-ingest/src/config.rs`).
4. Add a synthetic fixture under `fixtures/providers/<name>/` and a conformance
   case. A SQLite fixture also goes in `SQLITE_FIXTURES`
   (`crates/tv-adapters/src/conformance.rs`).
5. Document it in `docs/providers/SUPPORT_MATRIX.md` and a provider page. A new
   provider is **Supported**; **GA** needs the live-store check the support
   matrix describes. Details: [`docs/contributing/adapter-authoring.md`](docs/contributing/adapter-authoring.md).

## Security and privacy

- Never commit real session data, secrets, or API keys. Fixtures are synthetic.
- Every `TRACE_VAULT_*` variable the code reads is listed in
  `docs/reference/environment.md`, and a test enforces it. Do not add hidden ones.
- Do not weaken redaction, tombstone, or encryption defaults without an explicit decision.

## PR checklist

- `make ci` green (fmt, clippy `-D warnings`, tests, version/pin/dep checks,
  release-tooling self-test, smoke, regression, `cargo deny`).
- `mkdocs build --strict` green if docs changed.
- Docs updated in the same change as behavior; a `CHANGELOG.md` entry under
  `## [Unreleased]` for anything a user would notice.
- Claims stay within [`docs/concepts/claim-matrix.md`](docs/concepts/claim-matrix.md),
  and every test it cites exists.
