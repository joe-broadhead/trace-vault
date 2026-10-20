# Harness parity

What trace-vault ingests for each harness harness-relay can launch. This page
is the operator view of the [support matrix](SUPPORT_MATRIX.md) and of the
roots `context-pack --refresh` walks. It is not a live qualification.

The **GA** class is the v1.0.0 freeze: fixture conformance plus the private
dogfood recorded for that release. It was not re-run against the binaries on
this machine on 2026-10-20.

| Word | Meaning |
| --- | --- |
| GA | Frozen v1.0.0 class. Suitable for default examples. Not re-qualified on 2026-10-20. |
| Experimental | Fixture-backed. Not a production support promise. |
| Fixture | A synthetic store in tests. |
| Schema check | Column names read from a database file. No rows read. Nothing ingested. Not a context pack. |
| Wired | The source selects this path. |
| No | No adapter. harness-relay does not map the agent, so those sessions do not enter a pack. |

## Coverage

| harness-relay agent | trace-vault provider | Class | Refresh roots | What is stored |
| --- | --- | --- | --- | --- |
| `pi` | `pi` | GA | `~/.pi` | Sessions, events, and paired tools. No subagent row. |
| `claude` | `claude-code` | GA | `~/.claude` | Sessions, events, paired tools, and a parent link from `parentUuid`. |
| `codex` | `codex` | Experimental | `~/.codex` | Shallow session model. Paired tools. No native branch or subagent link. Parser 0.2.1. |
| `grok` | `grok` | GA | `~/.grok/sessions` | Events and chat history. Paired tools when `call_id` is present. No subagent link. Usage tick scale is provisional. |
| `opencode` | `opencode` | GA | Desktop store, plus each harness-relay bot store below | v1 `session` / `message` / `part` / `event` when those tables exist, and v2 `session_v2` / `session_message`. Parts are events. No paired tool row. `parent_id` is the session parent. |
| `opencode2` | `opencode` | GA | Same as `opencode` | harness-relay still maps this removed selector onto `opencode`. The store family is the same. |
| `hermes` | `hermes` | Experimental | `~/.hermes` | Sessions and messages only. `parent_session_id` is the session parent. Tool fields stay on the message payload. FTS is never ingested. |
| `openclaw` | `openclaw` | Experimental | `~/.openclaw` | SQLite and JSONL. `subagent_runs` are emitted. No paired tool row. |
| `prime` | — | No | — | — |
| `goose` | — | No | — | — |
| `pi-durable` | — | No | — | Separate from the `pi` adapter. |
| `generic` | — | No | — | — |
| `dsh` | — | No | — | Factory-dispatched in harness-relay. Not a catalog row there, and not a provider here. |

A missing directory is skipped. Unknown provider names produce no roots.

## OpenCode bot homes

harness-relay bots do not write the desktop OpenCode store. Each bot wrapper
sets `HOME` to `<assistant_root>/.home`, and OpenCode writes
`<HOME>/.local/share/opencode`.

`context-pack --refresh` for `opencode` or `opencode2` therefore includes:

- `~/.local/share/opencode` when that directory exists
- `<assistant_root>/.home/.local/share/opencode` when that directory exists
- `<assistant_root>/.local/share/opencode` when that directory exists

`assistant_root` is read from `~/.harness-relay/bots/*.toml` only. Comments are
ignored. The rest of the profile is not interpreted. A tilde in the value is
not expanded. Retired profiles in other directories are not read. The assistant
root itself is not walked.

### Schema check on 2026-10-20

Column names only. No rows were read and nothing was ingested. `opencode` on
`PATH` printed `opencode v2.0.26`. That line does not move the GA class.

| Store | v1 `session`, `message`, `part` | v2 `session_v2`, `session_message` |
| --- | --- | --- |
| Desktop `~/.local/share/opencode/opencode.db` | present | present |
| Two harness-relay bot databases, each at `<assistant_root>/.home/.local/share/opencode/opencode.db` | absent | present |

`session_v2.id` and `session_message.id` are the primary key. The table is not
`WITHOUT ROWID`, so `rowid` exists. The adapter selects named columns and
ignores the extra `session_v2` columns, including `project_id`,
`workspace_id`, and `agent`. `session_message` columns match the adapter
select: `id`, `session_id`, `type`, `seq`, `time_created`, `time_updated`,
`data`.

## What harness-relay passes

The gateway runs `trace-vault` as a subprocess. There is no shared crate.

`context-pack` receives `--vault` when configured, repeated
`--native-session provider:native`, optional `--logical-session`,
`--budget-tokens`, `--max-pack-bytes`, `--redaction`, optional `--refresh`,
optional `--include-tool-output`, and `--format json`.

It does not pass `--refresh-root`. `--include-file-effects` stays at the CLI
default, which is on. If an older binary rejects `--refresh`, harness-relay
retries the same call without that flag.

Provider map: `pi` → `pi`, `claude` → `claude-code`, `codex` → `codex`,
`grok` → `grok`, `opencode` and `opencode2` → `opencode`, `hermes` → `hermes`,
`openclaw` → `openclaw`. `prime`, `generic_cli`, `goose`, `pi-durable`, and
`dsh` are not mapped.

## Left without an adapter

`goose`, `pi-durable`, `dsh`, `prime`, and `generic` stay unwired. This tree
has no store contract and no synthetic fixture for them. The GA class does not
cover that absence.

## Capability flags

Flags on `trace-vault adapters` match the rows the adapter emits. A later
derivation is not a native flag. See [adapter authoring](ADAPTER_AUTHORING.md).

| Provider | Branches | Subagents | Tool pairing |
| --- | --- | --- | --- |
| `pi` | yes | no | yes |
| `claude-code` | yes | yes | yes |
| `codex` | no | no | yes |
| `grok` | no | no | yes |
| `opencode` | yes | yes | no |
| `hermes` | yes | no | no |
| `openclaw` | yes | yes | no |
