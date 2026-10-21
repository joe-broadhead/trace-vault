# trace-vault

<div align="center">

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-orange.svg?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Docs](https://img.shields.io/badge/docs-mkdocs%20material-blue.svg?logo=materialformkdocs&logoColor=white)](https://joe-broadhead.github.io/trace-vault/)
[![CI](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml)

</div>

```text
 _                                            _ _
| |_ _ __ __ _  ___ ___     __   ____ _ _   _| | |_
| __| '__/ _` |/ __/ _ \____\ \ / / _` | | | | | __|
| |_| | | (_| | (_|  __/_____\ V / (_| | |_| | | |_
 \__|_|  \__,_|\___\___|      \_/ \__,_|\__,_|_|\__|

        Every agent trace.
          One private vault.
```

<div align="center">

**The local evidence plane for agent work.**
Point it at your agent home directories and get a private, **read-only** SQLite
vault with exact provenance, rebuildable search and lineage, and trustworthy
export / backup / deletion.

[Docs](https://joe-broadhead.github.io/trace-vault/) ·
[Quickstart](docs/user/QUICKSTART.md) ·
[Context Packs](docs/user/CONTEXT_PACK.md) ·
[Providers](docs/providers/SUPPORT_MATRIX.md) ·
[Security](docs/security/THREAT_MODEL.md)

</div>

---

## What it does

trace-vault is a **private CLI and Rust library** for agent work traces:

1. **Discovers** the native stores of supported agent harnesses (JSONL and SQLite).
2. **Ingests them read-only** — it never writes a native store. SQLite ingest takes a shared lock through the online backup API. JSONL ingest does not lock.
3. **Preserves every observed record** with exact provenance (raw bytes, content
   hashes, coordinates) and a hash-chained evidence trail.
4. **Reconstructs canonical** sessions, events, tools, and occurrences, then
   **rebuilds derived** turns, lineage, usage, and full-text search.
5. **Serves** `search`, `sessions`, `lineage`, `usage`, `export`, `backup`,
   `restore`, and provenance-aware `delete`.

It is the **evidence plane**, not a harness: agent work is fragmented across Pi,
OpenCode, Grok, Claude Code, Codex, Hermes, OpenClaw, Goose, Prime, Pi Durable,
and dsh, and each keeps partial history. trace-vault unifies that evidence
**without becoming the source of truth** for any native tool.

| It is | It is not |
|-------|-----------|
| Local CLI + embeddable Rust library | Hosted SaaS or multi-tenant service |
| Read-only collector | Agent harness or long-running process |
| Rebuildable derived index | Replacement for a native session replay UI |
| Privacy-first private vault | A perfect secret detector |
| Evidence graph | Model memory / RAG system |

> **Not a system of record and not a sole archive.** Provider depth varies (see
> the support matrix), verification is strong but is not a complete zero-drop
> certificate on multi-GB vaults, and the repository is **private until the S3
> GO**. There is no required daemon, and installing the binary still does nothing. Ingest stays explicit; `enroll --commit` may install an optional external oneshot.

## Highlights

- **One vault, many harnesses** — unify Pi, Claude Code, Grok, OpenCode, Codex,
  Hermes, OpenClaw, Goose, Prime, Pi Durable, and dsh traces without becoming
  the source of truth for any of them. A generic argv harness has no store of
  its own.
- **Evidence, not inference** — seal what was observed with hashes and
  coordinates, then rebuild search, turns, and lineage on demand.
- **Local and private** — owner-only filesystem modes, no network calls, and
  provenance-aware deletion that survives rebuild.
- **Verifiable by default** — `verify`, backup/restore drills, and a
  claim→evidence matrix back the guarantees.

The binding invariants and product boundary live in the development contract
([AGENTS.md](AGENTS.md) / [VISION.md](docs/VISION.md)).

## 30-second quickstart

```bash
git clone https://github.com/joe-broadhead/trace-vault && cd trace-vault
cargo build --locked --release            # Rust 1.85+

export TRACE_VAULT_DIR=~/.trace-vault     # optional; this is the default
trace-vault init
trace-vault discover --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault ingest   --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault status
trace-vault search "migration"
trace-vault sessions --limit 20
trace-vault verify
trace-vault backup --out ~/Backups/trace-vault
```

Example `verify` shape (abridged):

```text
trace-vault verify
ok=true raw=1421 quarantine=0 fk_violations=0
note: verify is read-only: does not repair evidence, cursors, or blobs
```

The default vault lives at `~/.trace-vault` (mode `0700`, DB `0600` on Unix).
Prefer a packaged build (checksums + SBOM) by running
`./scripts/release-candidate.sh`; artifacts land under `dist/`.

## Providers

| Provider | Storage | Class |
|----------|---------|-------|
| Pi | JSONL | **GA** |
| Claude Code | JSONL | **GA** |
| Grok | events JSONL | **GA** (usage ticks provisional) |
| OpenCode | SQLite (v1 tables and OpenCode 2 `session_v2` / `session_message`, including a v2-only bot database) | **GA** |
| Codex | rollout JSONL | **Supported** (shallow session model) |
| Hermes | SQLite | **Supported** (messages and sessions only) |
| OpenClaw | SQLite + JSONL | **Supported** (no live store on 2026-10-20) |
| Goose | SQLite | **Supported** (sessions and messages only) |
| Prime | JSONL | **Supported** |
| Pi Durable | SQLite | **Supported** (separate from Pi) |
| dsh | JSONL | **Supported** (highest generation, including checksummed `.jsonl.zstd`) |

Full capability rows, fingerprints, parser versions, and class definitions live in
the [support matrix](docs/providers/SUPPORT_MATRIX.md). What harness-relay can
hand off, including OpenCode bot homes, is
[harness parity](docs/providers/HARNESS_PARITY.md). Adapters are isolated behind
one trait — see [adapter authoring](docs/providers/ADAPTER_AUTHORING.md).

## Cross-harness context

trace-vault can emit a **Context Pack** — a versioned, content-addressed JSON
document describing a logical session and its lineage — so a live gateway can
continue that work in a **different** harness without re-explaining it. Seeded
sessions carry an in-band marker that the adapters turn back into a canonical
`handoff` edge on ingest, so lineage is self-observed and re-ingest is idempotent.

See [Context Packs](docs/user/CONTEXT_PACK.md), ADR
[0010](docs/adr/0010-context-pack-contract.md), and the frozen
[contract schema](docs/contracts/context-pack.v1.schema.json).

## Workspace

| Crate | Role |
|-------|------|
| [`tv-domain`](crates/tv-domain) | Pure contracts: IDs, hashing, canonical/raw/source types |
| [`tv-adapters`](crates/tv-adapters) | Per-provider adapters, registry, and conformance suites |
| [`tv-ingest`](crates/tv-ingest) | Discovery, JSONL cursors, SQLite snapshots, ingest pipeline |
| [`tv-store`](crates/tv-store) | SQLite schema + migrations, commit engine, verify, export, security |
| [`tv-cli`](crates/tv-cli) | The `trace-vault` binary (clap surface only) |

Dependency direction is enforced: `tv-domain` ← `tv-store`/`tv-adapters` ←
`tv-ingest` ← `tv-cli` (`scripts/check_deps.sh`, run in CI).

## CLI cheatsheet

```bash
trace-vault init [--vault DIR]
trace-vault discover --root DIR [--root DIR ...]
trace-vault ingest   --root DIR [--rebuild]
trace-vault sync     [--root DIR]      # re-ingest tracked roots incrementally
trace-vault watch    [--interval-secs N] [--once]  # foreground continuous ingest (not a daemon)
trace-vault status | verify | doctor | rebuild

trace-vault search "query"          # FTS over redacted canonical text
trace-vault sessions [--limit N] | session <id> | lineage <id>
trace-vault repositories | files | usage | context-pack

trace-vault export --out DIR | backup --out DIR | restore --from BACKUP --to DIR | gc | retention
trace-vault delete --raw-record-id <id>      # provenance tombstone
trace-vault tombstones
trace-vault encrypt-key | support-bundle --out FILE
trace-vault adapters | conformance | completions <shell>
```

Exit codes: `0` ok · `1` error · `2` verify incompleteness, or a blob delete
whose `deletion_state` is `failed` · `3` hard verify failure, or a blob delete
still `pending` · `4` conformance failure · `5` not found. The full command
surface is in the [CLI manual](docs/man/trace-vault.1.md).

## Documentation

| Topic | Link |
|-------|------|
| Quickstart | [docs/user/QUICKSTART.md](docs/user/QUICKSTART.md) |
| Concepts | [docs/concepts/OVERVIEW.md](docs/concepts/OVERVIEW.md) |
| Context Packs | [docs/user/CONTEXT_PACK.md](docs/user/CONTEXT_PACK.md) |
| Providers | [docs/providers/SUPPORT_MATRIX.md](docs/providers/SUPPORT_MATRIX.md) |
| Layers | [docs/architecture/LAYERS.md](docs/architecture/LAYERS.md) |
| Data model | [docs/architecture/DATA_MODEL.md](docs/architecture/DATA_MODEL.md) |
| Security / threat model | [docs/security/THREAT_MODEL.md](docs/security/THREAT_MODEL.md) |
| Vision | [docs/VISION.md](docs/VISION.md) |
| Glossary | [docs/GLOSSARY.md](docs/GLOSSARY.md) |
| CI | [docs/development/ci.md](docs/development/ci.md) |
| Release process | [docs/development/release.md](docs/development/release.md) |

Site: **https://joe-broadhead.github.io/trace-vault/** (published when the
repository becomes public).

## Security

- Private defaults; **no network, no telemetry, no cloud services**.
- Optional AES-256-GCM blob encryption (`trace-vault encrypt-key`); inline
  `payload_json`, metadata, and FTS remain plaintext by design and are stated
  as such in the [threat model](docs/security/THREAT_MODEL.md).
- Redacted full-text search and support bundles that exclude raw payloads.
- Provenance tombstones: `delete --raw-record-id` redacts the body and cascades
  to descendant handoff seeds, so `rebuild` can never resurrect it.

Report issues per [SECURITY.md](SECURITY.md); full policy in
[docs/security/SECURITY.md](docs/security/SECURITY.md).

## Development

```bash
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
make ci                    # fmt + lint + test + version-check + smoke + deps + regression
./scripts/version_check.sh
mkdocs build --strict      # docs site
```

Contributor conventions: [CONTRIBUTING.md](CONTRIBUTING.md) and
[AGENTS.md](AGENTS.md).

## Release status

Ship track **v1.0.0**. Status [docs/release/STATUS.md](docs/release/STATUS.md),
gate [docs/release/RC_GATE.md](docs/release/RC_GATE.md). **Hard rule:** no
automation may make this repository public — only Joseph may change visibility
and authorize a public release.

## License

Dual-licensed under either of [Apache-2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option.
