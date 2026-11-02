# trace-vault

**A local, searchable, verifiable copy of your coding agents' session history.**

Coding agents such as Claude Code, Codex, OpenCode, Pi and Grok each keep
their own session history on your machine, in their own format. trace-vault
reads those files and keeps an exact copy of every record in one SQLite
database you own. You can then search it, list and inspect sessions across
agents, check it for corruption, back it up, delete things from it by
provenance, and hand a session to another agent as a Context Pack.

- **Read-only.** It never writes to an agent's files.
- **Local.** No network, no telemetry, no account. The vault is a directory
  only you can read.
- **Exact.** Every record keeps its original bytes, a SHA-256 hash and the
  exact place it came from, and `verify` checks the whole vault.
- **Not a replacement.** Keep your agents' own history too; see
  [Limitations](concepts/limitations.md).

## Start here

<div class="grid cards" markdown>

- :material-download: **[Install](getting-started/install.md)**: a release or `cargo install`
- :material-rocket-launch: **[Quickstart](getting-started/quickstart.md)**: a first vault in five minutes
- :material-sync: **[Keeping it fresh](guides/keeping-fresh.md)**: enrollment, `sync`, `watch`
- :material-swap-horizontal: **[Context Packs](guides/context-packs.md)**: continue a session in another harness
- :material-console: **[CLI reference](reference/cli.md)**: every command and flag
- :material-shield-lock: **[Threat model](security/THREAT_MODEL.md)**: what is and is not protected

</div>

## Providers

Pi, Claude Code, Grok and OpenCode (GA); Codex, Hermes, OpenClaw, Goose,
Prime, Pi Durable and dsh (Supported). What each class means, and each
provider's limits: [Providers](providers/SUPPORT_MATRIX.md).

## How it fits together

Sources are discovered and read through cursors, into four layers: **source**
(where and how far), **raw** (the exact bytes), **canonical** (one model of
sessions, events and tools across providers), and **derived** (turns, usage,
search, all rebuildable). Read [How trace-vault works](concepts/overview.md),
then the [data model](reference/data-model.md).
