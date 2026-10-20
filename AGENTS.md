# AGENTS.md

Guidance for coding agents working in this repository. The durable product
contract lives in [`docs/VISION.md`](https://github.com/joe-broadhead/trace-vault/blob/master/docs/VISION.md); this file is the day-to-day
development contract.

## What this is

`trace-vault` is a **private, read-only evidence vault for agent work
traces**. It points at agent home directories, ingests supported native stores
(JSONL + SQLite) without mutating them, and builds a private SQLite vault with
exact provenance, canonical sessions/events/tools, and rebuildable derived
projections (turns, lineage, usage, FTS).

It is **not** an agent harness, a model runtime, a RAG/vector store, a native
replay UI, a hosted service, or a billing system. It is the evidence plane.

## Layout

```text
crates/tv-domain/     # pure contracts: IDs, hashing, canonical/raw/source types
crates/tv-adapters/   # per-provider adapters + registry + conformance
crates/tv-ingest/     # discovery, JSONL cursors, SQLite snapshots, pipeline
crates/tv-store/      # SQLite schema/migrations, Vault commit engine, verify, export
crates/tv-cli/        # clap CLI only (no business logic)
docs/                 # MkDocs site source (see mkdocs.yml)
fixtures/providers/   # synthetic, committed conformance fixtures
scripts/              # release, soak, fault-kill, dogfood, fixture accounting
```

Dependency direction: `tv-domain` ← `tv-store`/`tv-adapters` ← `tv-ingest` ← `tv-cli`.

## Non-negotiable invariants

1. **Read-only collection.** Never write to a native provider file or DB. SQLite
   is read via a snapshot, never the live file.
2. **Zero silent drops.** Every observed record ends in an explicit state:
   complete / partial / unknown / excluded / quarantined / failed. Verify counts them.
3. **Exact provenance.** Raw bytes + content hash + coordinates are immutable once sealed.
4. **Deterministic identities.** IDs come from canonical encodings; derived layers
   must be rebuildable and byte-stable.
5. **Copies are not unique executions.** Distinguish occurrences from unique content.
6. **Privacy by default.** Owner-only FS modes, redacted FTS, no telemetry, support
   bundles exclude raw payloads.
7. **Fail closed.** Encryption without a key, path escape, verify hard failures, and
   restore adoption gates all refuse rather than guess.
8. **No daemon.** Collection is on-demand.

## High-signal commands

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
./scripts/version_check.sh
./scripts/check_action_pins.sh
make smoke          # init → ingest fixtures → verify
make conformance
mkdocs build --strict
```

A `justfile` provides the same targets; `make ci` runs the core gate.

## Development rules

- Keep provider behavior behind the `Adapter` trait (`crates/tv-adapters/src/sdk.rs`).
  Adapters emit envelopes + emissions; only `Vault::commit_batch` writes tables.
- A new schema change is a **new migration** appended to `MIGRATION_V*`; never edit a
  shipped one. Opening a newer `user_version` fails closed.
- Derived tables are disposable: wipe + rebuild must reproduce them from raw/canonical.
- Every quarantined/unknown/failed record must be visible in `verify`, never swallowed.
- Docs must not describe behavior that does not exist.

## Adding a provider

1. Implement `Adapter` in its own module under `crates/tv-adapters/src/providers/`.
2. Register it in `registry.rs` and re-export from `lib.rs` + `providers/mod.rs`.
3. Add discovery rules in `crates/tv-ingest/src/discover.rs`.
4. Add a synthetic fixture under `fixtures/providers/<name>/` and a conformance case.
5. Update `docs/providers/SUPPORT_MATRIX.md` with an honest GA/experimental class.

## Security and privacy

- Never commit real session data, secrets, or API keys. Fixtures are synthetic.
- `TRACE_VAULT_*` env vars are documented in the CLI reference; do not add hidden ones.
- Do not weaken redaction, tombstone, or encryption defaults without an explicit decision.

## PR checklist

- `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` green.
- `./scripts/version_check.sh` and `./scripts/check_action_pins.sh` green.
- `mkdocs build --strict` green if `docs/` changed.
- Docs updated in the same change as behavior.
- Claims stay within [`docs/architecture/CLAIM_MATRIX.md`](https://github.com/joe-broadhead/trace-vault/blob/master/docs/architecture/CLAIM_MATRIX.md).

## Tests

The test surface is declared in `test-segments.toml`; the entrypoint is
`scripts/test.sh`. There is no other test command.

- List segments: `scripts/test.sh --list` (add `--json` for agents).
- Run the default set: `scripts/test.sh`; run every non-nightly segment:
  `scripts/test.sh --full`; run a subset: `--segment <id>`.
- Prove every test belongs to exactly one segment: `scripts/test.sh --verify`.
- Rust test segments use `cargo nextest` per crate. `--all-features` is a no-op
  today (no crate declares features) and no test is `#[ignore]`d.
- Qualification scripts (`soak`, `rc-drills`, `clean-install-smoke`, ...) are
  declared with `nightly = true` and run only when `--nightly` is passed.
- Never invoke `cargo test` directly or add an unlisted test command; add a
  segment instead.
