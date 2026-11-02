# Providers

trace-vault reads eleven agent harnesses. Each has an adapter with its own
parser version and schema fingerprints; `trace-vault adapters` prints them,
along with the test-only `reference` adapters. The two classes are defined
[below](#classes).

| Provider | Adapter | Source kinds | Fingerprints | Parser | Class |
|----------|---------|--------------|--------------|--------|-------|
| Pi | `pi` | jsonl_file | pi-jsonl-v3 | 0.2.1 | **GA** |
| Claude Code | `claude-code` | jsonl_file | claude-code-jsonl-v1 | 0.3.0 | **GA** (subagent sidechains are child sessions; events order by timestamp, then byte offset) |
| Grok | `grok` | jsonl_file | grok-events-v1, grok-chat-history-v1 | 0.2.1 | **GA** (usage tick scale provisional; pairs `call_id` or `tool_call_id`) |
| OpenCode | `opencode` | sqlite_db | opencode-sqlite-v1:* | 0.2.2 | **GA** (parts depth may quarantine unresolved rows; reads v1 tables and the OpenCode 2 `session_v2`/`session_message` tables, which may be the only tables in a harness-relay bot database; `session_v2.parent_id` is the session parent) |
| Codex | `codex` | jsonl_file | codex-rollout-v1 | 0.2.2 | **Supported** (shallow session model; also pairs `custom_tool_call` and `tool_search_call`; `forked_from_id` stays unlinked) |
| Hermes | `hermes` | sqlite_db | hermes-state-v1:schema=* | 0.2.2 | **Supported** (sessions/messages only; REAL clocks; FTS never ingested) |
| OpenClaw | `openclaw` | sqlite_db, jsonl_file | openclaw-sqlite-v1:schema=*, openclaw-jsonl-v3 | 0.2.1 | **Supported** (fixture contract only: no live OpenClaw store has been checked) |
| Goose | `goose` | sqlite_db | goose-sessions-v1 | 0.2.2 | **Supported** (sessions/messages only; `toolCall.value.name`; `toolResult.status`; unix-second clocks; recipe JSON is not read; `sub_agent` is not a parent) |
| Prime | `prime` | jsonl_file | prime-jsonl-v1 | 0.2.1 | **Supported** (`parentId` is an event parent; tool status is `message.details.status`; sessions and sessions-archive only) |
| Pi Durable | `pi-durable` | sqlite_db | pi-durable-sqlite-v1 | 0.2.2 | **Supported** (numeric conversation ids; root native id is the source file stem; `parent.conversationId` is the branch; `owner` is not a subagent) |
| dsh | `dsh` | jsonl_file | dsh-session-jsonl-v3 | 0.2.1 | **Supported** (writer format v4; fingerprint name stays `dsh-session-jsonl-v3`; highest generation only; checksummed `.jsonl.zstd` decoded; `.zst` and gzip skipped; header `parentSession` is not `parent_session_id`) |

## Classes

| Class | Meaning |
|-------|---------|
| **GA** | Fixture conformance, plus an ingest of a live store of the provider when the class was set, plus later schema checks against named versions. Suitable for default examples. Pi, Claude Code, Grok and OpenCode. |
| **Supported** | Fixture conformance and a schema check (column and key names only) against a named installed version, with the limits in the table. Not checked end to end against a live store. |

A schema check reads names, not session content, and is not an end-to-end
check. The versions checked are on each provider's page and in
[Harness parity](HARNESS_PARITY.md#schema-checked-versions). `enroll` prints
each root's class.

## Conventional discovery roots

`enroll` and `context-pack --refresh` walk these directories, not whole
provider homes, and read each one only with its own provider's adapter.

| Provider | Typical paths |
|----------|----------------|
| Pi | `~/.pi/agent/sessions/**/*.jsonl` |
| Claude Code | `~/.claude/projects/**/*.jsonl`, including `<session>/subagents/agent-*.jsonl` |
| Codex | `~/.codex/sessions/**/*.jsonl`, `~/.codex/archived_sessions/**/*.jsonl` |
| Grok | `~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl` |
| OpenCode | `~/.local/share/opencode/opencode.db`, plus each harness-relay bot store at `<assistant_root>/.home/.local/share/opencode` or `<assistant_root>/.local/share/opencode` when `~/.harness-relay/bots/*.toml` sets `assistant_root` and that directory exists. See [Harness parity](HARNESS_PARITY.md). |
| Hermes | `~/.hermes/state.db` |
| OpenClaw | `~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl`, plus `<assistant_root>/.openclaw` and an absolute `[openclaw] state_dir` when a harness-relay bot profile names that directory and it exists |
| Goose | `~/.local/share/goose/sessions/sessions.db` |
| Prime | `~/.prime/agent/sessions/**/*.jsonl`, `~/.prime/agent/sessions-archive/**/*.jsonl` |
| Pi Durable | `~/.harness-relay/pi-durable/sessions/*.sqlite`, plus `<assistant_root>/.harness-relay/pi-durable/sessions` when a harness-relay bot profile names that root and the directory exists |
| dsh | `~/.dsh/sessions/<project>/<session>/session.jsonl` or `session.vN.jsonl`, plain or `.jsonl.zstd`, highest generation only. Also `<home>/sessions` when a bot profile's `[dsh] home` exists and that `sessions` directory exists. |

Earlier versions enrolled the whole `~/.pi`, `~/.claude` and `~/.codex`.
Run `enroll --commit` again to enroll the session directories instead. A root
you passed to `ingest` yourself stays tracked for `sync` as it is.

## How discovery classifies a file

Discovery never matches a substring of the absolute path: store directories
match whole path components, and name rules read only the path **below** the
walk root. A Grok or Pi store under `~/code/claude-tools` is not Claude Code.
In order:

1. dsh session logs (a `.dsh` store or a bot `[dsh] home`), highest generation only.
2. A single `--provider` (and every enrolled root) forces that provider. A file
   its adapter cannot read (for example a `.db` under a Pi root) is skipped.
3. The innermost store directory that holds the file: `.claude`, `.codex`,
   `.grok`, `.pi`, `.prime`, `.openclaw`, `.hermes`, `.dsh`,
   `.local/share/opencode`, `.local/share/goose`, `.harness-relay/pi-durable`,
   `agent-state/<bot>/pi-durable`, or the fixture layout `providers/<id>`. The
   store may lie below the walk root, contain it (`--root ~/.claude/projects`),
   or start above it (`--root ~/.local/share` for Goose, `--root
   fixtures/providers` for the fixtures); a store below the root wins. Goose
   reads only `sessions.db`; Hermes reads only `state.db`.
4. Name heuristics on the path below the root (`rollout-*.jsonl` is Codex,
   `opencode.db` is OpenCode, `state.db` is Hermes, and so on).

Walking stops at depth 16. `.git`, `node_modules`, `.cache`, `__pycache__`,
`.venv`, `venv`, `.tox`, and OpenCode's `snapshot/` are not walked. Discovery
refuses a root that is the home directory, a directory containing it, or a
filesystem mount point (including `/`); the ingest reports that as an error.
`exclude_path_substrings` and `exclude_providers` (vault config) still apply.

### Unrecognized files

A `.jsonl`, `.db`, `.sqlite`, or `.sqlite3` file that no rule above claims is
**skipped and counted**, not ingested. `discover` and `ingest` print
`unrecognized=N`, and `ingest --json` carries an `unrecognized` count. Pass
`--include-unrecognized` to `discover`, `ingest`, `sync`, or `watch` to read
them with the generic `reference` adapters (`reference` for JSONL,
`reference-sqlite` for any SQLite `events` table). Those adapters exist for
conformance and tests; their sessions carry provider `reference`.

## Privacy notes

Fixtures under `fixtures/providers/` are synthetic. Live ingest may contain secrets — never commit real sessions. Hermes FTS tables are never ingested as content.

## Aliases

`claude` is accepted for `claude-code`, and `opencode2` for `opencode`, by
`enroll --provider` and `context-pack --native-session`. A generic CLI harness
has no session store of its own and is not a provider; when it launches one of
the agents above, that agent's provider applies.
