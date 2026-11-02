# Harness parity

What trace-vault stores for each agent harness harness-relay can launch, and
the directories `context-pack --refresh` ingests for it. The classes are
defined in the [support matrix](SUPPORT_MATRIX.md#classes).

## Coverage

| harness-relay agent | trace-vault provider | Class | Refresh roots | What is stored |
| --- | --- | --- | --- | --- |
| `pi` | `pi` | GA | `~/.pi/agent/sessions` | Sessions, events, and paired tools. No subagent row. |
| `claude` | `claude-code` | GA | `~/.claude/projects` | Sessions, events, paired tools, and a parent link from `parentUuid`. A subagent sidechain is a child session with `parent_session_id`. Events order by timestamp, then byte offset. Parser 0.3.0. |
| `codex` | `codex` | Supported | `~/.codex/sessions`, `~/.codex/archived_sessions` | Shallow session model. Pairs `function_call`, `custom_tool_call`, and `tool_search_call` on `payload.call_id`. `forked_from_id` stays unlinked. No native branch or subagent link. Parser 0.2.2. |
| `grok` | `grok` | GA | `~/.grok/sessions` | Events and chat history. Paired tools on `call_id` or `tool_call_id`. No subagent link. Usage tick scale is provisional. Parser 0.2.1. |
| `opencode` | `opencode` | GA | Desktop store, plus each harness-relay bot store below | v1 `session` / `message` / `part` / `event` when those tables exist, and v2 `session_v2` / `session_message`. Parts are events. No paired tool row. `parent_id` and `session_v2.parent_id` are the session parent. `fork_session_id` is not. Unix-millisecond clocks become RFC3339. Parser 0.2.2. |
| `opencode2` | `opencode` | GA | Same as `opencode` | An alias of `opencode`: the same store family. |
| `hermes` | `hermes` | Supported | `~/.hermes`, plus `HERMES_HOME` when that directory is not the home directory or `/` | Sessions and messages only. `parent_session_id` is the session parent. REAL clocks become RFC3339 when they are unix seconds or milliseconds. Tool fields stay on the message payload. FTS is never ingested. Parser 0.2.2. A file named `state.db` is hermes. |
| `openclaw` | `openclaw` | Supported | `~/.openclaw`, each bot `<assistant_root>/.openclaw`, and an absolute `[openclaw] state_dir` | SQLite and JSONL on the fixture contract. A `subagent_runs` row is its own session: the run id is the native id and `parent_session_id` points at the parent. No paired tool row. `acp_sessions.created_at` is the session start. No live store has been checked. Parser 0.2.1. |
| `prime` | `prime` | Supported | `~/.prime/agent/sessions`, `~/.prime/agent/sessions-archive` | JSONL. The session id is the `session` line, otherwise the file stem. That line is the session metadata. `parentId` is the previous event. Tool status is `message.details.status`. `rlmDepth` is not a child session. Parser 0.2.1. |
| `goose` | `goose` | Supported | `~/.local/share/goose/sessions` | `sessions` and `messages` only. Tool name is `toolCall.value.name`. Status is `toolResult.status`. Unix-second clocks; `sessions.created_at` is the session start. Recipe and extension columns are not read. `session_type` stays on the session. A `sub_agent` row has no parent link. Parser 0.2.2. |
| `pi-durable` | `pi-durable` | Supported | `~/.harness-relay/pi-durable/sessions` when present, plus each bot directory below | Separate from `pi`. Numeric ids. The root native id is the source file stem. A child keeps its decimal id and points at `parent.conversationId`. `owner` is not a subagent. Parser 0.2.2. |
| `dsh` | `dsh` | Supported | `~/.dsh/sessions`, plus each bot `[dsh] home` `/sessions` | Highest canonical generation only. Header `id` is the native id. Checksummed `.jsonl.zstd` is decoded. `.zst` and gzip are skipped. A mixed plain and zstd directory is skipped. Header `parentSession` is not a session parent. Parser 0.2.1. Fingerprint name stays `dsh-session-jsonl-v3`. |
| `generic` | — | No | — | No native store. An argv template has nothing to parse. If that template launches a CLI above, that CLI's provider applies. |

A missing directory is skipped. An unknown provider name produces no roots.

## OpenCode bot homes

harness-relay does not set `HOME` or `XDG_DATA_HOME` for an OpenCode bot.
Refresh still walks the desktop store and each bot `assistant_root` below.

`context-pack --refresh` for `opencode` or `opencode2` therefore includes:

- `~/.local/share/opencode` when that directory exists
- `<assistant_root>/.home/.local/share/opencode` when that directory exists
- `<assistant_root>/.local/share/opencode` when that directory exists

`assistant_root` is read from `~/.harness-relay/bots/*.toml`, or from
`HARNESS_RELAY_BOTS_DIR` when that directory exists. A leading `~/` expands to
the home directory. `~user` is not expanded. Comments are ignored. Retired
profiles in other directories are not read. The assistant root itself is not
walked.

### OpenCode 2 tables

The desktop store of OpenCode v2.0.26 holds both the v1 tables (`session`,
`message`, `part`) and the v2 tables (`session_v2`, `session_message`). A
harness-relay bot database may hold only the v2 tables; the adapter reads
whichever exist.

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

It does not pass `--refresh-root`, and leaves `working_state` on (the
default). The provider ids the two sides share are `pi`, `claude-code`,
`codex`, `grok`, `opencode`, `hermes`, `openclaw`, `goose`, `prime`,
`pi-durable` and `dsh`; `claude` and `opencode2` are aliases. How harness-relay
retries and renders a pack is documented by harness-relay.

## Schema-checked versions

Each check read column and key names from an installed version. No session
text was stored and nothing was ingested.

| Harness | Version | What the check established |
| --- | --- | --- |
| `pi` | 1.3.0 | Tool calls nested in `message`. Top-level `toolCalls` still apply when `message` is absent. |
| `claude` | Claude Code 2.1.296 | No shape change from the fixture. |
| `codex` | codex-cli 0.162.1 | `custom_tool_call` and `tool_search_call` pair on `payload.call_id`. `forked_from_id` stays unlinked. |
| `grok` | 1.0.50 | `tool_completed.tool_call_id` and `assistant.tool_calls`. `session_search.sqlite` is not read. |
| `opencode` | v2.0.26 | `session_v2.parent_id` is the session parent. See [OpenCode 2 tables](#opencode-2-tables). |
| `hermes` | v0.21.6 | `started_at`, `ended_at` and `messages.timestamp` are REAL. |
| `openclaw` | 2026.9.9 | No session store existed to check; the adapter follows the fixture contract. |
| `goose` | 1.54.0 | `sessions.db`. `created_timestamp` is integer Unix seconds. The tool name is `toolCall.value.name`. |
| `prime` | `prime-agent` 0.10.0 | Session logs under `~/.prime/agent/sessions` and `sessions-archive`. |
| `pi-durable` | package 1.3.0 | Conversation and entry ids are numbers. `owner` is not a parent. |
| `dsh` | 0.2.1-rc.2 | Writer format v4 under `~/.dsh/sessions`. Checksummed, concatenated `.jsonl.zstd`. |

## Still without an adapter

`generic` has no on-disk session format: there is nothing to parse in an argv
template. If the template launches one of the CLIs above, that CLI's provider
applies.

## Pi Durable bot homes

harness-relay writes Pi Durable sessions under the turn work directory at
`<work>/.harness-relay/pi-durable/sessions/<id>.sqlite`.

`context-pack --refresh` for `pi-durable` therefore includes:

- `~/.harness-relay/pi-durable/sessions` when that directory exists
- `<assistant_root>/.harness-relay/pi-durable/sessions` when that directory exists

`assistant_root` is read the same way as the OpenCode bot homes above.

## dsh bot homes

`context-pack --refresh` for `dsh` includes `~/.dsh/sessions` when that
directory exists, and `<home>/sessions` when a bot profile sets `[dsh] home`
and that directory exists. That bot `sessions` directory is a dsh tree because
the refresh pass is scoped to dsh. A root is not a dsh tree only because its
path ends in `/sessions`. Grok, Prime, and Pi Durable keep their own
classifiers. Only the `[dsh]` table is read. Comments are ignored. A leading
`~/` expands to the home directory. `~user` is not expanded. This scan does
not use `assistant_root`.

## Capability flags

Flags on `trace-vault adapters` match the rows the adapter emits. A later
derivation is not a native flag. See [adapter authoring](../contributing/adapter-authoring.md).

| Provider | Branches | Subagents | Tool pairing |
| --- | --- | --- | --- |
| `pi` | yes | no | yes |
| `claude-code` | yes | yes | yes |
| `codex` | no | no | yes |
| `grok` | no | no | yes |
| `opencode` | yes | no | no |
| `hermes` | yes | no | no |
| `openclaw` | yes | yes | no |
| `goose` | no | no | yes |
| `prime` | yes | no | yes |
| `pi-durable` | yes | no | yes |
| `dsh` | no | no | yes |
