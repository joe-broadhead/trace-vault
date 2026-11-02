# trace-vault

<div align="center">

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 1.85+](https://img.shields.io/badge/Rust-1.85%2B-orange.svg?logo=rust&logoColor=white)](https://www.rust-lang.org/)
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

**trace-vault copies the session history your coding agents keep on your
machine into one local database you can search, check, back up and export.**

Claude Code, Codex, OpenCode, Pi, Grok and other agents each store their
sessions in their own format and place. trace-vault reads those files (it
never changes them), keeps an exact copy of every record with a hash and the
place it came from, and gives you one view across all of them: search,
sessions, tool calls, file changes, token usage, lineage between sessions, and
Context Packs that hand a session to a different agent. It is a single binary
with no service, no account and no network access.

It is **for** developers and teams who run several coding agents and want a
private, verifiable record of what those agents did. It is **not** an agent
harness, a memory or RAG system, a hosted service, or a replacement for your
agents' own history: keep that too.

> **Status: pre-release.** Interfaces may still change between versions; see
> the [changelog](CHANGELOG.md).

## Install

Download the archive for your platform from
[GitHub Releases](https://github.com/joe-broadhead/trace-vault/releases),
verify it against the release's cosign-signed `SHA256SUMS`
([how](docs/getting-started/install.md#verifying-a-download)), and put
`bin/trace-vault` on your `PATH`. Or build from source with Rust 1.85 or newer:

```sh
git clone https://github.com/joe-broadhead/trace-vault && cd trace-vault
cargo install --locked --path crates/tv-cli
trace-vault --version
trace-vault conformance       # every adapter against its built-in fixtures; reads nothing of yours
```

Releases are built for macOS (Apple silicon) and Linux (x86_64). Other
platforms: [Install](docs/getting-started/install.md).

## Quickstart

```sh
trace-vault enroll                     # preview the agent session directories found; reads and writes nothing
trace-vault enroll --commit            # create ~/.trace-vault, ingest them, and schedule a refresh every 60 s
trace-vault status                     # what was collected
trace-vault sessions --limit 20        # newest sessions across every agent
trace-vault search "migration"         # full-text search over redacted text
trace-vault verify                     # 0 clean · 2 incompleteness (normal on live data) · 3 integrity failure
trace-vault backup --out ~/Backups/trace-vault
```

The scheduled refresh is a per-user launchd agent or systemd timer that runs
`trace-vault sync --enrolled` and exits. Prefer to run it yourself? Add
`--no-supervisor`, or skip enrollment and name directories:

```sh
trace-vault ingest --root ~/.claude/projects --root ~/.codex/sessions --root ~/.pi/agent/sessions
trace-vault sync                       # later: re-reads only what changed
```

Undo with `trace-vault unenroll` (removes the scheduled job) and
`rm -rf ~/.trace-vault`. More: [Quickstart](docs/getting-started/quickstart.md).

## What you get

- **Eleven agents in one place.** Pi, Claude Code, Grok and OpenCode (GA);
  Codex, Hermes, OpenClaw, Goose, Prime, Pi Durable and dsh (Supported, with
  per-provider limits). [Providers](docs/providers/SUPPORT_MATRIX.md).
- **Exact, incremental collection.** Each record keeps its bytes, SHA-256 and
  coordinate. Cursors mean a refresh reads only what changed; a record that
  cannot be parsed is quarantined and counted, never silently dropped.
- **Search and inspection.** Sessions, lineage, tool calls, file effects,
  repositories and token usage, rebuilt from the evidence on demand.
- **Context Packs.** A bounded, deterministic, trust-labelled JSON handoff of
  one or more sessions, so another agent can continue the work.
  [Guide](docs/guides/context-packs.md) ·
  [contract](docs/contracts/context-pack.md).
- **Verify, backup, restore.** `verify` checks hashes, cursors, byte ranges and
  references; `restore` verifies a backup before adopting it.
- **Deletion by provenance.** `delete` redacts a record and everything derived
  from it, and a tombstone keeps it from coming back on the next ingest.

Honest limits: hashes detect corruption, not tampering; redaction is
pattern-based; usage costs are estimates; `verify` is not a proof of
completeness. See [Limitations](docs/concepts/limitations.md) and the
[claim matrix](docs/concepts/claim-matrix.md), which ties each claim to its
tests.

## Security

trace-vault never writes to your agents' files and makes no network
connections. The vault is a directory only your user can read (`0700`, files
`0600`). The search index, Context Packs and support bundles hold redacted
text. Optional AES-256-GCM encryption covers records larger than 64 KiB, with
the key in a file outside the vault or the macOS keychain; smaller records,
metadata and derived data stay plaintext, and nothing protects the vault from
software running as your own user. Details: the
[threat model](docs/security/THREAT_MODEL.md) and
[encryption guide](docs/guides/encryption.md). Report vulnerabilities
privately as described in [SECURITY.md](SECURITY.md).

## Documentation

The site is <https://joe-broadhead.github.io/trace-vault/>, built from
[`docs/`](docs/index.md).

| | |
|---|---|
| Getting started | [Install](docs/getting-started/install.md) · [Quickstart](docs/getting-started/quickstart.md) |
| Guides | [Keeping it fresh](docs/guides/keeping-fresh.md) · [Context Packs](docs/guides/context-packs.md) · [Backup and restore](docs/guides/backup-and-restore.md) · [Encryption](docs/guides/encryption.md) · [Deleting data](docs/guides/deleting-data.md) · [Troubleshooting](docs/guides/troubleshooting.md) |
| Reference | [CLI](docs/reference/cli.md) · [Exit codes](docs/reference/exit-codes.md) · [Environment](docs/reference/environment.md) · [Vault directory](docs/reference/vault-directory.md) · [Data model](docs/reference/data-model.md) |
| Concepts | [How it works](docs/concepts/overview.md) · [Limitations](docs/concepts/limitations.md) · [Glossary](docs/concepts/glossary.md) · [Vision](docs/concepts/vision.md) |
| Decisions | [ADRs](docs/adr/) |

## Contributing

```sh
make ci       # fmt, clippy, tests, version/pin/dependency checks, release-tooling self-test, smoke, regression, cargo deny
make docs     # mkdocs build --strict
```

See [CONTRIBUTING.md](CONTRIBUTING.md), the
[development guide](docs/contributing/development.md), and
[AGENTS.md](AGENTS.md) for the rules coding agents follow here. Everyone
taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Dual-licensed under either of [Apache-2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option.
