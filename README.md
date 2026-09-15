# trace-vault

[![ci](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml/badge.svg)](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml)
[![docs](https://github.com/joe-broadhead/trace-vault/actions/workflows/docs.yml/badge.svg)](https://github.com/joe-broadhead/trace-vault/actions/workflows/docs.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

**v1.0.0** — local-first vault for agent work traces (repository **private** until S3 GO).

> 📖 Docs: <https://joe-broadhead.github.io/trace-vault/> (published when the repository is public)
>
> See [`docs/release/STATUS.md`](docs/release/STATUS.md) and [`docs/release/RC_GATE.md`](docs/release/RC_GATE.md).  
> **Not a sole archive.** No network listeners, telemetry, or cloud services.

## One-sentence promise (VISION)

> Point `trace-vault` at your agent home directories and get a private SQLite vault that ingests supported traces read-only, preserves every observed record with exact provenance, reconstructs lineage without double-counting copies, and exposes search, audit, export, backup, and deletion you can actually trust.

Full vision: [`docs/VISION.md`](docs/VISION.md) · [issue #1](https://github.com/joe-broadhead/trace-vault/issues/1).

**Honesty:** provider depth varies (see support matrix GA vs experimental); verification is strong but not a complete zero-drop certificate on multi-GB vaults; do not treat this as a sole archival system of record.

## Why it exists

Agent work is fragmented across harnesses. Pi, OpenCode, Grok, Claude Code, Codex, Hermes, and OpenClaw each keep partial history. trace-vault unifies that evidence **without becoming the source of truth** for any native tool.

## What it is / is not

| Is | Is not |
|----|--------|
| Local CLI + library | Hosted SaaS / multi-tenant service |
| Read-only collector | Agent harness or supervisor |
| Rebuildable derived index | Replacement for native session replay |
| Privacy-first vault | Perfect secret detector |
| Evidence graph | Model memory / RAG system |

## Install (from source)

```sh
git clone https://github.com/joe-broadhead/trace-vault
cd trace-vault
cargo build --locked --release
install -m 755 target/release/trace-vault ~/.local/bin/trace-vault   # optional
```

Requires **Rust 1.85+** (see `rust-toolchain.toml`).

Or use the release script (checksums + SBOM):

```sh
./scripts/release-candidate.sh
# artifacts under dist/
```

## First run

```sh
export TRACE_VAULT_DIR=~/.trace-vault   # optional

trace-vault init
trace-vault discover --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault status
trace-vault search "migration"
trace-vault sessions --limit 20
trace-vault verify
trace-vault backup --out ~/Backups/trace-vault
```

Default vault: `~/.trace-vault` (mode `0700`, DB `0600` on Unix).

## Providers (v1.0.0 — GA vs experimental)

| Provider | Storage | Class |
|----------|---------|--------|
| Pi | JSONL | **GA** |
| Claude Code | JSONL | **GA** |
| Grok | events JSONL | **GA** (usage ticks provisional) |
| OpenCode | SQLite | **GA** |
| Codex | rollout JSONL | Experimental (shallow session model) |
| Hermes | SQLite | Experimental (messages/sessions only) |
| OpenClaw | SQLite + JSONL | Experimental |

> StarTrace support was removed; see the support matrix for the current provider set.

Details: [`docs/providers/SUPPORT_MATRIX.md`](docs/providers/SUPPORT_MATRIX.md).

## Architecture (layers)

1. **Source** — discovery, snapshots, cursors, ingest runs  
2. **Raw** — immutable records + content-addressed blobs  
3. **Canonical** — sessions, events, tools, occurrences  
4. **Derived** — turns, branches, correlations, FTS5 (rebuildable)

See [`docs/architecture/LAYERS.md`](docs/architecture/LAYERS.md) and [`docs/architecture/M3.md`](docs/architecture/M3.md).

## Security highlights

- Private defaults; no network/telemetry  
- Optional AES-256-GCM blob encryption (`trace-vault encrypt-key`)  
- Redacted FTS; support bundles exclude raw payloads  
- Provenance tombstones (`delete --raw-record-id`)  
- Threat model: [`docs/security/THREAT_MODEL.md`](docs/security/THREAT_MODEL.md)

## Command surface

```
init config discover ingest status verify doctor rebuild
search sessions session lineage repositories files usage context-pack
export backup restore gc retention delete tombstones
encrypt-key support-bundle adapters conformance completions
```

Exit codes: `0` ok · `1` error · `2` ingest warnings · `3` verify fail · `4` conformance fail · `5` not found.

## Product contract

- Vision: [`docs/VISION.md`](docs/VISION.md)
- Glossary: [`docs/GLOSSARY.md`](docs/GLOSSARY.md)
- Claim matrix: [`docs/architecture/CLAIM_MATRIX.md`](docs/architecture/CLAIM_MATRIX.md)

## Development

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
just ci                    # if just is installed
make ci                    # equivalent Make targets
./scripts/version_check.sh # VERSION ↔ Cargo ↔ CHANGELOG
./scripts/check_action_pins.sh
mkdocs build --strict      # docs site
./scripts/soak.sh
./scripts/dogfood-qualify.sh
```

Agent/contributor conventions: [`AGENTS.md`](AGENTS.md).

## Release candidate

Ship track: **v1.0.0** (Linear S0–S3). Status: [`docs/release/STATUS.md`](docs/release/STATUS.md). Gate: [`docs/release/RC_GATE.md`](docs/release/RC_GATE.md).

**Hard rule:** no automation may make this repository public. Only Joseph may change visibility and authorize any public release.

## License

Dual **Apache-2.0 OR MIT** — see `LICENSE-APACHE` and `LICENSE-MIT`.

## Links

- Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md)  
- Security: [`docs/security/SECURITY.md`](docs/security/SECURITY.md)  
- Changelog: [`CHANGELOG.md`](CHANGELOG.md)  
- Support: [`SUPPORT.md`](SUPPORT.md)  
