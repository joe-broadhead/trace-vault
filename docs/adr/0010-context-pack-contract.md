# ADR 0010: Context Pack is the cross-repo handoff contract

## Status
Accepted. Amended: trust levels and fenced rendering, open-schema
compatibility, origin elisions, primary-first budgeting, golden pack, and the
first-line, first-user-message rule for the handoff marker.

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
`docs/contracts/context-pack.v1.schema.json`. The normative rules for producer
and consumer are in [`docs/contracts/context-pack.md`](../contracts/context-pack.md).

- The Context Pack is the **only** contract between the two repositories. No shared
  crate, database, service, or daemon.
- Construction is deterministic and model-free. Every drop is recorded in
  `budget.elided` (zero-silent-drop), including a requested origin selector
  that matched no session (`kind: origin`, with the `selector`).
- `origin.segments[0]` is the primary origin. Budget trims drop from the front
  of `turns`, which lists older siblings first and the primary last, so the
  primary's turns are kept in preference to its siblings.
- Every turn carries a `trust` label. User-role text that the harness inserted
  (instruction files, environment context, command output, meta and compaction
  messages, earlier handoff seeds) is `harness_injected`, not `user`.
- Consumers render every turn as quoted history inside fenced blocks whose
  delimiter is drawn at random per rendered pack, never as instructions. The
  delimiter is random because turn text is attacker-influenced: a fixed or
  content-derived delimiter can be closed from inside a turn.
- Compatibility within `pack_version` 1 is additive: new optional properties
  and new `role`, `trust` and `elision.kind` values. The schema's objects are
  open, consumers ignore unknown properties, map an unknown trust to
  `untrusted_tool_output`, and verify `pack_id`/`integrity` over the raw JSON.
- `integrity` is unkeyed SHA-256: corruption detection, not tamper evidence.
- trace-vault stays read-only: it never writes a native store. Seeding a new native
  session is harness-relay's job.
- Provenance is in-band: the seed carries a `[trace-vault:handoff …]` marker, and
  adapters emit a canonical `handoff` edge from the origin segment on ingest, making the
  handoff self-observing evidence.
- The marker counts only as the whole first line (after optional whitespace)
  of the seeded session's **first user-authored message**. In tool output,
  file contents, harness-injected context, subagent prompts, assistant text or
  any later message it is ordinary text. Trace content is attacker-influenced,
  and a marker accepted anywhere would let a crafted file join a logical
  session, forge lineage and steer deletion cascades. A consumer therefore
  writes the marker on line 1, before any persona or instructions.
- A committed golden pack (`docs/contracts/fixtures/context-pack.v1.golden.json`),
  rebuilt by a test from synthetic sources, is the cross-repo fixture.

## Consequences
- The two repos can release independently; only the schema version must agree.
- Pack construction is rebuildable/derived and can be wiped and regenerated.
- Deletion must follow handoff edges so a derivative seed cannot resurrect deleted
  origin evidence inside the vault.
- A breaking format change bumps the major `pack_version` and is a deliberate release
  decision, not an incidental edit.
- A consumer that renders turns without their trust label, or relabels a seed
  as user text, breaks the contract. harness-relay must render by the fencing
  rules and must check for an `origin` elision before naming `segments[0]` in
  its handoff marker.
- Every new field is declared in the schema first: the producer's contract test
  rejects any property the schema does not declare, and the golden test fails
  on any change to the golden pack.
