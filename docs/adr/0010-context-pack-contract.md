# ADR 0010: Context Pack is the cross-repo handoff contract

## Status
Accepted (post-1.0.0)

## Context
An operator working in one harness (e.g. grok) wants to continue the same
conversation in a different harness (e.g. opencode or pi) without re-explaining.
Native sessions are opaque and harness-owned, so "the same session" can only mean
one **logical session** composed of multiple **native segments**. The component that
can reconstruct cross-harness context is trace-vault; the component that owns the live
session and can write into a harness is harness-relay.

## Decision
trace-vault exposes exactly one new read-only surface for this: `context-pack`
(CLI) / `build_context_pack` (library). It emits a bounded, deterministic,
provenance-exact **Context Pack** defined by
`docs/contracts/context-pack.v1.schema.json`.

- The Context Pack is the **only** contract between the two repositories. No shared
  crate, database, service, or daemon.
- Construction is deterministic and model-free. Truncation is always recorded in
  `budget.elided` (zero-silent-drop).
- Tool and model text carry an explicit `trust` label; consumers must treat it as data.
- trace-vault stays read-only: it never writes a native store. Seeding a new native
  session is harness-relay's job.
- Provenance is in-band: the seed carries a `[trace-vault:handoff …]` marker, and
  adapters emit a canonical `handoff` edge from the origin segment on ingest, making the
  handoff self-observing evidence.

## Consequences
- The two repos can release independently; only the schema version must agree.
- Pack construction is rebuildable/derived and can be wiped and regenerated.
- Deletion must follow handoff edges so a derivative seed cannot resurrect deleted
  origin evidence inside the vault.
- A breaking format change bumps the major `pack_version` and is a deliberate release
  decision, not an incidental edit.
