# Context Packs

A **Context Pack** is a bounded, deterministic JSON document built from the
evidence of one or more sessions. It lets a different agent harness continue
work without you re-explaining it. The harness-relay gateway uses packs to start a new native session, in another harness, with what the
previous one knew; any other tool can read them the same way.

Native sessions belong to the harness that wrote them, so this is not a
session transplant. It is one **logical session** made of several **native
segments**, each seeded with what the earlier ones knew.

- Contract, normative for consumers: [Context Pack v1](../contracts/context-pack.md)
- JSON Schema: [`context-pack.v1.schema.json`](../contracts/context-pack.v1.schema.json)
- Golden pack for consumer tests: `docs/contracts/fixtures/context-pack.v1.golden.json`
- Why it works this way: [ADR 0010](../adr/0010-context-pack-contract.md)

## Building a pack

```sh
# By provider and native session id (what a harness knows)
trace-vault context-pack --native-session codex:019a2f… --out /tmp/pack.json

# The newest ingested session of a provider
trace-vault context-pack --native-session claude:latest

# By vault session id, or several sessions at once
trace-vault context-pack --session sess_abc --session sess_def

# Every session tagged with a logical session id
trace-vault context-pack --logical-session ls_1234

# For reading, not for machines
trace-vault context-pack --native-session pi:latest --format markdown
```

Every option, with its default, is in the
[CLI reference](../reference/cli.md#context-pack). The ones you are most likely
to change:

- `--budget-tokens` (default 12000) and `--max-pack-bytes` (default 256 KiB)
  bound the size.
- `--redaction strict` also masks random-looking tokens. Use it for a pack you
  send to another vendor's model.
- `--include-tool-output` adds tool output, labelled `untrusted_tool_output`.
- `--no-file-effects` leaves out `working_state` (files, tools, repositories)
  so its bytes go to turns.

`context-pack` exits 0 with a pack, 5 when no selector matched any session
(including `<provider>:latest` with no ingested session), and 1 on an error.
When some selectors match and others do not, the pack is built and each miss
is recorded as an `origin` elision.

## What a pack guarantees

- **Deterministic.** The same evidence gives the same `pack_id`, whatever the
  `generated_at`. `integrity` is a SHA-256 over the rest of the pack. Both are
  unkeyed: they detect corruption, not a deliberate edit.
- **Bounded, with nothing dropped silently.** Every trim, policy exclusion and
  unresolved selector is recorded in `budget.elided`.
- **Primary last.** The first selector that resolves is the primary origin,
  `origin.segments[0]`. `turns` lists older siblings first and the primary's
  turns last, and budgets drop from the front, so the primary's turns go last.
- **Trust-labelled.** Every turn says who wrote it: `user`, `model`, `tool`,
  `untrusted_tool_output`, or `harness_injected` for text a harness put in the
  user role (an `AGENTS.md`, environment context, command output, compaction
  summaries, an earlier handoff seed). A consumer renders every turn as
  fenced, quoted history, never as instructions; see
  [trust levels and rendering](../contracts/context-pack.md#trust-levels-and-rendering).
- **Redacted by default.** Known credential formats are masked before text
  leaves the vault: private keys, credentialed URLs, `Authorization` and
  `Bearer` values, cookies, vendor token formats, secret-looking keys and
  `key=value` pairs. Redaction is pattern-based, so a secret with no
  recognisable shape can pass; review a pack before you send it somewhere you
  do not trust.
- **Read-only on native stores.** Building a pack never writes an agent's
  files. Without `--refresh` it only reads the vault.

## Keeping the pack fresh

A pack reflects what is already in the vault. `--refresh` ingests first:

- the **origin providers'** own session directories (each read with that
  provider's adapter), and
- every root this vault already tracks.

It never walks unrelated stores. The directories each provider refreshes,
including harness-relay bot homes, are listed in
[Harness parity](../providers/HARNESS_PARITY.md#coverage).
`--refresh-root <DIR>` replaces that set with exactly the roots you name.

A refresh only ingests; it does not rebuild search or usage, because a pack
reads canonical events directly. If the refresh fails, or the vault stays
busy for the whole `--lock-timeout`, it prints `warn: refresh skipped: …` and
the pack is built from what is already ingested.

To keep the vault current without a handoff, see
[Keeping the vault fresh](keeping-fresh.md).

## Handoff lineage

A consumer that starts a new session from a pack puts a marker on the first
line of the first message:

```text
[trace-vault:handoff v1 pack=cp_… origin=sess_… logical=ls_…]
```

When trace-vault later ingests that session, the marker becomes a `handoff`
edge from the origin session and tags the session with the logical id. The
handoff is evidence the vault observed itself.

The marker counts only where a seed puts it:

- it must be the whole **first line** of the message; only whitespace may come
  before it, so a quote, code fence or other text means the message is about a
  marker, not a seed;
- the message must be the session's **first user-authored message**. Tool
  output, file contents a tool read, harness-injected context, subagent
  prompts, assistant text and later messages never count.

A marker anywhere else is ordinary text: no edge, no logical session, no
deletion cascade.

- A handoff whose origin session was never ingested is incompleteness
  (`verify` exits 2), not corruption.
- A handoff cycle is a hard `verify` failure.
- Deleting origin evidence also tombstones and redacts the seed records that
  embed it, so `rebuild` cannot bring the origin's content back.

## What it does not do

- It does not write a native session. Seeding one is the consumer's job.
- It does not summarise with a model. Building a pack is deterministic.
- It does not merge or deduplicate across sessions; it presents them in order.
