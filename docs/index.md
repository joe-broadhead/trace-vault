# trace-vault

**The local evidence plane for agent work.**

Point `trace-vault` at your agent home directories and get a private SQLite vault
that ingests supported traces **read-only**, preserves every observed record with
exact provenance, reconstructs lineage without double-counting copies, and exposes
search, audit, export, backup, and deletion you can actually trust.

!!! warning "Not a sole archive"
    trace-vault is **not** a system of record and makes **no network, telemetry,
    or cloud** calls. Provider depth varies; verification is strong but is not a
    complete zero-drop certificate on multi-GB vaults. See the
    [claim matrix](architecture/CLAIM_MATRIX.md).

## Why it exists

Agent work is fragmented across harnesses. Pi, OpenCode, Grok, Claude Code, Codex,
Hermes, and OpenClaw each keep partial history. trace-vault unifies that evidence
**without becoming the source of truth** for any native tool.

| Is | Is not |
|----|--------|
| Local CLI + library | Hosted SaaS / multi-tenant service |
| Read-only collector | Agent harness or supervisor |
| Rebuildable derived index | Replacement for native session replay |
| Privacy-first vault | Perfect secret detector |
| Evidence graph | Model memory / RAG system |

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
| Codex | rollout JSONL | Experimental (shallow session model) |
| Hermes | SQLite | Experimental (messages/sessions only) |
| OpenClaw | SQLite + JSONL | Experimental |

See the [support matrix](providers/SUPPORT_MATRIX.md) for the current provider set.

## Architecture

1. **Source** — discovery, snapshots, cursors, ingest runs
2. **Raw** — immutable records + content-addressed blobs
3. **Canonical** — sessions, events, tools, occurrences
4. **Derived** — turns, branches, correlations, FTS5 (rebuildable)

Start with [Layers](architecture/LAYERS.md), then the
[data model](architecture/DATA_MODEL.md) and [M3 derived](architecture/M3.md).

## Cross-harness context

trace-vault can emit a **Context Pack** — a versioned, content-addressed JSON
document describing a logical session and its lineage — that a live gateway can
use to continue work in a different harness. See
[Context Packs](user/CONTEXT_PACK.md) and the
[contract schema](https://github.com/joe-broadhead/trace-vault/blob/main/docs/contracts/context-pack.v1.schema.json).

## Security

- Private defaults; no network, no telemetry
- Optional AES-256-GCM blob encryption (`trace-vault encrypt-key`)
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
