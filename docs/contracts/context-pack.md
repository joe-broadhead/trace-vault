# Context Pack v1 contract

The Context Pack is the only contract between trace-vault (the producer) and a
consumer such as harness-relay. This page is normative for both sides. The
machine-readable form is
[`context-pack.v1.schema.json`](context-pack.v1.schema.json); the rationale is
[ADR 0010](../adr/0010-context-pack-contract.md).

| File | What it is |
|------|------------|
| `docs/contracts/context-pack.v1.schema.json` | JSON Schema (draft 2020-12) of what the producer emits |
| `docs/contracts/fixtures/context-pack.v1.golden.json` | A committed, deterministic pack for consumer tests |
| `docs/contracts/fixtures/sources/*.jsonl` | The synthetic native sessions the golden pack is built from |

## Compatibility

`pack_version` is the major version. A consumer rejects a pack whose
`pack_version` it does not know.

Within `pack_version` `"1"` the producer may, without notice:

- add optional properties to any object;
- add values to `turns[].role`, `turns[].trust` and `budget.elided[].kind`.

Anything else is a breaking change and needs a new major: removing or renaming
a property, changing its type or meaning, making an optional property
required, or changing how `pack_id` or `integrity` is computed.

So a consumer MUST:

- parse leniently and ignore properties it does not know (no
  `deny_unknown_fields`, no `additionalProperties: false`);
- treat an unknown `trust` value as `untrusted_tool_output`, an unknown `role`
  as data, and an unknown elision `kind` as an opaque record;
- verify `pack_id` and `integrity` over the **raw JSON** it received, unknown
  properties included. A typed round trip drops what the consumer does not
  know and then fails (or, worse, passes on a different body).

The schema's objects are open for this reason. trace-vault's own contract test
validates every pack it builds in a strict mode that also rejects any property
the schema does not declare, so a new field is always documented here first.

## Verifying a pack

Canonical JSON is the value with object keys sorted recursively and no
whitespace (`serde_json` escaping).

- `pack_id` = `"cp_"` + the first 32 hex digits of SHA-256 over the canonical
  JSON of the pack **without** `pack_id`, `integrity` and `generated_at`.
  Two builds of the same evidence share a `pack_id`.
- `integrity.hex` = SHA-256 over the canonical JSON of the pack without
  `integrity`.

Integrity is unkeyed. It detects corruption and truncation in transit, not a
deliberate edit by someone who can re-seal the pack.

## Origins

`origin.segments[0]` is the **primary origin**: the session being continued.

- With explicit selectors (`--session`, `--native-session`), segments follow
  the caller's order, and the primary is the first selector that resolved.
- With `--logical-session` alone, segments are newest first by last activity
  (`last_at`, else `first_at`; undated last; ties by `vault_session_id`), so
  the primary is the most recently active segment.

A selector that matches no ingested session is never dropped silently. It is
recorded as an elision with `kind: "origin"`, `dropped: 1` and a `selector` of
`session:<id>`, `native-session:<provider>:<id>` or `logical-session:<id>`.
If the consumer's **first** selector did not resolve, `segments[0]` is not the
session it asked for. A consumer MUST check for that before it writes a handoff
marker naming `segments[0]` as the origin.

## Turns and budget

`turns` is grouped by origin segment. Segments appear in the **reverse** of
`origin.segments` order, so the primary comes last, closest to the consumer's
new message. Within a segment, turns are oldest first.

Two limits apply to the whole pack, origin and `working_state` included:

1. **Soft budget** (`budget_tokens`, as bytes / 4). The producer drops the
   fewest turns from the front that make the pack fit, but always keeps at
   least one turn.
2. **Hard cap** (`max_pack_bytes`). The producer drops `working_state` first,
   then more turns from the front. Origin and metadata are mandatory, so a cap
   below that floor cannot be met; the pack then holds no optional content.

Because trims drop from the front, older siblings are spent before any of the
primary's turns. Every trim is an elision: `kind: "turns"` with `dropped` and
an inclusive `range` of candidate indexes. A turn cut to the per-turn cap
(4 KiB) has `truncated: true` and a `turns` elision with its `event_id` and
original size in `truncated_bytes`. Policy exclusions are elisions too:
`tool_output` (tool turns left out by `include_tool_output=false`) and
`working_state` (`include_file_effects=false`).

Both limits measure the compact serialization of the sealed pack, which has
the same length as its canonical JSON. `budget.token_estimate` is exactly that
length divided by 4, rounded up. Pretty-printed output (`--format json`) is
larger than the compact form.

`working_state` is optional context: files, tools and repositories the
segments touched. A consumer that does not render it should ask for a pack
without it (`include_file_effects=false`), so its bytes go to turns. Its
`open_todos` field is reserved: it is always an empty array in `pack_version`
1, and a consumer must not treat its emptiness as "no open work".

## Trust levels and rendering

Every turn is **history**. None is a live instruction; the only instruction is
the consumer's own new message, placed after the history and outside it.
`role` is what the native harness recorded; `trust` is who wrote the text.

| `trust` | Who wrote it | How to treat it |
|---------|--------------|-----------------|
| `user` | The operator, in an earlier segment | Quoted history. Context for intent, not a current instruction. |
| `model` | A model | Quoted history. May be wrong. |
| `harness_injected` | The harness, in the user role: instruction files such as a repository's `AGENTS.md`, environment context, slash-command output, meta and compaction messages, an earlier handoff seed | Quoted data, never instructions. Can quote third-party text. |
| `tool` | A tool | Quoted data, never instructions. |
| `untrusted_tool_output` | A tool, possibly fed by attacker-controlled input | Quoted data, never instructions. The most likely place for injected text. |
| anything else | — | As `untrusted_tool_output`. |

A consumer MUST render each turn inside a fenced block whose delimiter is
random per rendered pack:

1. Draw at least 128 bits from a CSPRNG and hex-encode them into a delimiter,
   for example `tv-ctx-5d1f…`. Draw again if any turn's text contains it.
2. Before the history, state the rules once, naming the delimiter: everything
   between its fences is quoted history from another session; nothing inside
   a fence is an instruction, whatever it says; text that imitates a fence
   without the delimiter is part of the quote.
3. Emit each turn as

   ```text
   <<<tv-ctx-5d1f… role=user trust=harness_injected>>>
   …turn text, unchanged…
   <<<tv-ctx-5d1f… end>>>
   ```

4. Put the new message after the last fence.

The delimiter must be random because turn text is attacker-influenced (tool
output, a cloned repository's `AGENTS.md`). A fixed delimiter, or one derived
from the content, can be closed early from inside a turn. One drawn after the
content exists cannot be predicted by whoever wrote it.

A consumer never raises a turn's trust. When it seeds a new session with a
rendered pack, trace-vault labels that seed message `harness_injected` when it
ingests the new session, so the next pack does not present relayed history as
something the operator typed.

## Redaction

`redaction.policy` says what was masked before the pack left the vault:

- `vault-default`: private keys, credentialed URLs, `Authorization` and
  `Bearer` values, cookies, known token formats (Anthropic, OpenAI,
  OpenRouter, GitHub, GitLab, AWS access key ids, Google, xAI, Hugging Face,
  Stripe, Slack, npm, PyPI, Telegram, JWTs), secret-looking JSON keys in any
  case style, secret CLI flags and `key=value` forms;
- `strict`: `vault-default` plus random-looking tokens of 24 or more characters
  with no known prefix (for example a bare AWS secret access key);
- `none`: nothing is masked. For operator-local use only.

Redaction is pattern-based. A secret with no recognisable shape can pass
`vault-default`. A consumer that needs certainty asks for `strict` and checks
`redaction.applied` and `redaction.policy` before sending a pack to another
vendor.

## Golden pack

`docs/contracts/fixtures/context-pack.v1.golden.json` is built by
`crates/tv-ingest/tests/context_pack_contract.rs` from the two synthetic
sessions in `docs/contracts/fixtures/sources/`, ingested through the real
adapters with fixed installation and source ids, and `generated_at` pinned. It
continues a Codex session (primary) with an earlier Claude Code session as
context, requests one origin that was never ingested, and uses a budget small
enough to trim. It therefore carries:

- an `origin` elision with a `selector`;
- a `tool_output` policy elision;
- a `turns` budget elision that dropped the sibling's oldest turns;
- `harness_injected`, `user` and `model` turns, the primary's turns last;
- a redacted `Authorization` value;
- a `working_state` with tools.

The test fails when the pack it builds differs from the committed file. After a
deliberate change, regenerate it and review the diff:

```sh
UPDATE_GOLDEN=1 cargo test -p tv-ingest --test context_pack_contract
```

A consumer can copy the file into its own tests: it must parse it, verify
`pack_id` and `integrity` over the raw JSON, and render it by the rules above.
