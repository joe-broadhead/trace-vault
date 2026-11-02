# Context Packs (cross-harness handoff)

A **Context Pack** is a bounded, deterministic, provenance-exact projection of a
session's evidence. It exists so a different agent harness can continue the same
conversation without you re-explaining it: `harness-relay` consumes a pack to seed
the first native session of a new harness segment.

- Contract (normative for consumers): [`docs/contracts/context-pack.md`](../contracts/context-pack.md)
- Contract schema: [`docs/contracts/context-pack.v1.schema.json`](../contracts/context-pack.v1.schema.json)
- Golden pack for consumer tests: `docs/contracts/fixtures/context-pack.v1.golden.json`
- Rationale: [`docs/adr/0010-context-pack-contract.md`](../adr/0010-context-pack-contract.md)

## Honest framing

Native sessions are opaque and provider-owned, so this is not a literal session
transplant. It is one **logical session** composed of multiple **native segments**,
where each new segment is seeded with what the previous ones knew. That is the only
achievable and honest form of "continue in another harness".

## Building a pack

```sh
# By native session id (preferred: harness-relay knows these from state.json)
trace-vault context-pack --native-session grok:grok-sess-1 --out /tmp/pack.json

# By vault session id, or several at once
trace-vault context-pack --session sess_abc --session sess_def

# Everything tagged with a logical session id
trace-vault context-pack --logical-session ls_1234

# Human-readable inspection
trace-vault context-pack --native-session opencode:ses_abc --format markdown
```

Options:

| Flag | Default | Meaning |
|------|---------|---------|
| `--session <id>` | — | Resolve by vault session id or native session id (repeatable) |
| `--native-session <p>:<id>` | — | Resolve by provider + native session id (repeatable). `<p>:latest` is that provider's newest ingested session by event time, not the newest session in the vault |
| `--logical-session <id>` | — | Resolve every session tagged with this logical id |
| `--budget-tokens <n>` | `12000` | Soft budget for the whole pack, in tokens of 4 bytes. Drops the oldest turns, keeps at least one |
| `--max-pack-bytes <n>` | `262144` | Hard cap on the compact JSON size. Drops `working_state`, then turns |
| `--redaction <p>` | `default` | `default` (known credential shapes) · `strict` (also random-looking tokens) · `none` |
| `--include-tool-output` | off | Include tool output as `untrusted_tool_output` turns |
| `--include-file-effects` | on | Include `working_state` (files, repositories, tools). Off: no `working_state`, its bytes go to turns |
| `--format <f>` | `json` | `json` · `markdown` |
| `--out <path>` | stdout | Write the pack to a file |

Exit codes: `0` ok · `5` no session matched · `1` error.

## Guarantees

- **Deterministic.** Same content → same `pack_id`, independent of `generated_at`.
  The `pack_id` is content-addressed; `integrity.hex` binds everything else.
- **Bounded.** Composition records every drop in `budget.elided`, including a
  requested origin that matched no ingested session (`kind: origin`, with the
  `selector`). If even the hard cap is below the mandatory origin/metadata
  floor, the pack contains no optional content and records why — nothing is
  silently dropped. `budget.token_estimate` is the exact compact size divided
  by 4.
- **Primary first.** The first selector that resolves is `origin.segments[0]`.
  `turns` lists older siblings first and the primary last, and budgets drop
  from the front, so the primary's turns are the last to go.
- **Trust-labeled.** Every turn carries `trust`. User-role text a harness
  inserted (an `AGENTS.md`, environment context, slash-command output, meta and
  compaction messages, an earlier handoff seed) is `harness_injected`, not
  `user`. Tool output is excluded by default and, when included, is always
  `untrusted_tool_output`. Consumers render every turn as fenced, quoted data,
  never instructions; see the [contract](../contracts/context-pack.md#trust-levels-and-rendering).
- **Redacted by default.** Known credential shapes are masked before text
  leaves the vault: private keys, credentialed URLs, `Authorization`/`Bearer`
  values, cookies, vendor token formats, secret-looking keys and `key=value`
  forms. Redaction is pattern-based; `--redaction strict` also masks
  random-looking tokens with no known prefix.
- **Read-only native stores.** Building a pack never writes a native store.
  `--refresh` does ingest into this vault's raw and canonical tables. Without
  that flag, building a pack only reads them.

## Keeping the vault fresh

A pack reflects whatever is already in the vault. `enroll` is orthogonal to
context-pack. `--refresh` does not read `enrollment.json` and does not walk
every enrolled harness. `--refresh-root`, when non-empty, stays a short-circuit
and is the entire set. Ingest stays explicit.

- `context-pack --refresh` ingests the **origin providers'** default stores (plus
  anything the vault already tracks) immediately before building. Each origin
  is forced only onto that provider's own stores, so an absolute OpenClaw
  `state_dir` stays `openclaw`. Roots the vault already tracks are ingested
  without forcing a provider. A non-empty `--refresh-root` replaces that set
  and is not forced. Handing off a
  `pi` origin ingests `~/.pi/agent/sessions` when that directory exists, and also every root
  this vault already tracks. It does not discover an unrelated home. An `opencode` origin also includes each
  harness-relay bot OpenCode directory named by `assistant_root` in
  `~/.harness-relay/bots/*.toml`, when that directory exists. Goose refreshes
  `~/.local/share/goose/sessions`. Prime refreshes `~/.prime/agent/sessions`
  and `~/.prime/agent/sessions-archive`. dsh refreshes `~/.dsh/sessions` and
  each bot `[dsh] home` joined with `sessions`, when that directory exists.
  Pi Durable refreshes `~/.harness-relay/pi-durable/sessions` and each bot
  `<assistant_root>/.harness-relay/pi-durable/sessions` when those directories
  exist. OpenClaw refreshes `~/.openclaw`, each bot
  `<assistant_root>/.openclaw`, and an absolute `[openclaw] state_dir` when
  that directory exists. `claude:latest` reads rows stored as `claude-code`.
  The gateway asks for a provider only when its own map names it. That map
  names the same eleven harness ids. The installed gateway process does not
  change until its binary is replaced, and it does not call trace-vault
  unless `[context]` is enabled.
  Unrelated stores,
  which can be many GB, are never walked. This is the flag `harness-relay`
  passes. It **ingests only**: a
  pack's turns, tools, and file effects all read canonical events, so building
  one never triggers the global derived rebuild (which scans every event).
  Derived projections such as `search` and `usage` are refreshed by `sync`,
  `watch`, `rebuild`, or `ingest`.
- `trace-vault sync` re-ingests the roots the vault already tracks; `sync --root
  DIR` bootstraps a root you have not ingested yet.
- `trace-vault watch` keeps those roots fresh continuously in the foreground
  (polling every `--interval-secs`, default 5). It remains the foreground
  poller of tracked roots, not the enrolled timer. It is **not** a daemon: it is a
  normal foreground process you stop with Ctrl-C, and it only ever touches the
  roots the vault already tracks. Use it when you want the vault current without
  a handoff to trigger a refresh.

Both are incremental: cursors mean only new or changed records are read, so a
refresh right after a turn is cheap.

## Handoff lineage and deletion

A seeded session's first user message begins with an in-band marker
(`[trace-vault:handoff v1 pack=… origin=… logical=…]`). On ingest, trace-vault turns
it into a canonical `handoff` edge from the origin session to the seeded session,
and tags the session with its logical id. This makes the handoff *evidence*, not a
side claim.

The marker counts only where a harness-relay seed puts it:

- It must be the whole **first line** of the message. Only whitespace may come
  before it; a quote, a code fence, or other text means the message is about a
  marker, not a seed.
- The message must be the session's **first user-authored message**: role
  `user`, typed by the user. Tool output, file contents a tool read, harness
  injections (Codex instructions and environment context, Claude meta lines),
  subagent prompts, and assistant text never count, and neither does any later
  message. A JSONL source keeps this on its cursor, so a message appended after
  an earlier pass is still not the first.

A marker anywhere else is ingested as ordinary text and creates no edge, no
logical session, and no deletion cascade.

- A handoff origin that was never ingested is reported as **incompleteness**
  (`handoff_origin_orphans`, exit 2), not corruption — the seed is still valid.
- A handoff **cycle** is a hard integrity failure.
- Deleting origin evidence (`delete --raw-record-id`/`--source-id`) **cascades**:
  the descendant seed records are tombstoned and redacted in the same transaction,
  so `rebuild` cannot resurrect origin content embedded in a handoff segment.
  Native harness stores are never modified.

## What it does not do

- It does not write a native session. That is `harness-relay`'s job.
- It does not summarize with a model. Composition is model-free and deterministic.
- It does not merge or deduplicate across origin sessions; it presents them in order.
