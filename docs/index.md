# trace-vault

**The local evidence plane for agent work.**

Point `trace-vault` at your agent home directories and get a private, read-only
SQLite vault for agent work traces.

!!! warning "Not a sole archive"
    trace-vault is **not** a system of record and makes **no network, telemetry,
    or cloud** calls. Provider depth varies; verification is strong but is not a
    complete zero-drop certificate on multi-GB vaults. See the
    [claim matrix](architecture/CLAIM_MATRIX.md).

The full product boundary (what `trace-vault` is and is not) is the durable
contract in [VISION.md](VISION.md).

## 30-second path

```bash
git clone https://github.com/joe-broadhead/trace-vault
cd trace-vault
cargo build --locked --release

export TRACE_VAULT_DIR=~/.trace-vault        # optional
trace-vault init
trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault status
trace-vault search "migration"
trace-vault verify
```

Requires **Rust 1.85+** (see `rust-toolchain.toml`). The default vault is
`~/.trace-vault` (mode `0700`, DB `0600` on Unix).

## Providers

| Provider | Storage | Class |
|----------|---------|-------|
| Pi | JSONL | **GA** |
| Claude Code | JSONL | **GA** |
| Grok | events JSONL | **GA** (usage ticks provisional) |
| OpenCode | SQLite | **GA** |
| Codex | rollout JSONL | **Supported** (shallow session model) |
| Hermes | SQLite | **Supported** (messages and sessions only) |
| OpenClaw | SQLite + JSONL | **Supported** (no live store on 2026-10-20) |
| Goose | SQLite | **Supported** |
| Prime | JSONL | **Supported** |
| Pi Durable | SQLite | **Supported** |
| dsh | JSONL | **Supported** (highest generation, including checksummed `.jsonl.zstd`) |

See the [support matrix](providers/SUPPORT_MATRIX.md) for the current provider set
and [harness parity](providers/HARNESS_PARITY.md) for what a harness-relay handoff
can refresh.

## Architecture

1. **Source** — discovery, snapshots, cursors, ingest runs
2. **Raw** — immutable records + content-addressed blobs
3. **Canonical** — sessions, events, tools, occurrences
4. **Derived** — turns, branches, correlations, FTS5 (rebuildable)

Start with [Layers](architecture/LAYERS.md), then the
[data model](architecture/DATA_MODEL.md).

## Cross-harness context

trace-vault can emit a **Context Pack** — a versioned, content-addressed JSON
document describing a logical session and its lineage — that a live gateway can
use to continue work in a different harness. See
[Context Packs](user/CONTEXT_PACK.md) and the
[contract schema](https://github.com/joe-broadhead/trace-vault/blob/master/docs/contracts/context-pack.v1.schema.json).

## Security

- Private defaults; no network, no telemetry
- Optional AES-256-GCM encryption of oversized records, with the key outside the vault (`trace-vault encrypt-key`)
- Redacted FTS; support bundles exclude raw payloads
- Provenance tombstones (`delete --raw-record-id`)

Read the [threat model](security/THREAT_MODEL.md) and [security policy](security/SECURITY.md).

## Where to go next

<div class="grid cards" markdown>

- :material-rocket-launch: **[Quickstart](user/QUICKSTART.md)** — first vault in minutes
- :material-sitemap: **[Architecture](architecture/LAYERS.md)** — how the layers fit
- :material-database: **[Data model](architecture/DATA_MODEL.md)** — tables and identities
- :material-shield-lock: **[Security](security/THREAT_MODEL.md)** — threats and controls
- :material-book-open-variant: **[Vision](VISION.md)** — the product contract
- :material-account-group: **[Contributing](development/contributing.md)** — build and PR flow

</div>
