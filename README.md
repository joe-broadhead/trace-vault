# trace-vault

**Pre-release (M4 hardened).** Local-first, lossless master database of agent work traces.

> Status: **private development**. M1–M4: core, eight providers, product CLI, security/reliability qualification. No network listeners, telemetry, or cloud features.

## What it is

trace-vault ingests supported agent traces **read-only**, preserves every source record with exact provenance, and stores a rebuildable local SQLite vault for audit and search (search lands in M3).

## M1–M2 (this tree)

- Rust workspace with dependency direction: `tv-domain` → `tv-store` / `tv-adapters` → `tv-ingest` → `tv-cli`
- Versioned SQLite migrations and canonical schema
- Content-addressed blobs, immutable raw records, quarantine
- Streaming JSONL reader with byte cursors
- WAL-consistent SQLite snapshots (online backup)
- Transactional batch ingest (cursor advances only with committed output)
- Adapter SDK + capability manifests + reference adapters
- Conformance suite for reference + key providers
- Eight provider adapters (JSONL + SQLite) with sanitized fixtures
- Derived turns, branches, correlations, FTS5 search, export/backup/restore
- Full operator CLI: search, sessions, lineage, repositories, files, usage, export, rebuild, gc, retention
- M4: AES-GCM optional encryption, path hostility checks, tombstones, support bundles, fault/scale tests, threat model
- CLI: `init`, `status`, `discover`, `ingest`, `verify`, `doctor`, `conformance`, `adapters`

## Quick start

```sh
cargo build --locked --release
./target/release/trace-vault init
./target/release/trace-vault status
./target/release/trace-vault discover --root ./fixtures
./target/release/trace-vault ingest --root ./fixtures
./target/release/trace-vault verify
./target/release/trace-vault conformance
```

Default vault directory: `~/.trace-vault` (override with `--vault` or `TRACE_VAULT_DIR`).

## Workspace layout

| Crate | Role |
|-------|------|
| `tv-domain` | IDs, hashing, canonical contracts, raw envelopes |
| `tv-store` | SQLite, migrations, blobs, verify |
| `tv-adapters` | Adapter trait, reference adapters, conformance |
| `tv-ingest` | Discovery, JSONL, snapshots, pipeline |
| `tv-cli` | `trace-vault` binary |

## Non-goals (v0.1)

Not a harness, not model memory, not hosted SaaS, not a backup product. Native stores remain authoritative.

## License

Apache-2.0 OR MIT (see `LICENSE-APACHE`, `LICENSE-MIT`).

## Linear

Production readiness program: project **trace-vault** (M0–M5). This commit implements **M1 — Lossless Core & Deterministic Ingestion**.
