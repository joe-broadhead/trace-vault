# Provider support matrix (Blood `0.0.25` edition)

Capability rows are hand-curated from the adapters registered in `tv/adapters.blood` (13 total: the 11 providers below plus the `reference` and `reference-sqlite` conformance self-test adapters; aliases `claude` → `claude-code` and `opencode2` → `opencode`). **GA** is the frozen
v1.0.0 class: Pi, Claude Code, Grok, and OpenCode. **Supported** is a production
contract against a named installed version. It is not that class. Do not advertise
every provider as GA. Historical Rust `1.0.0` evidence is preserved on branch `rust-archive` (tag `rust-archive-9431342`).

| Provider | Adapter | Source kinds | Fingerprints | Parser | Class |
|----------|---------|--------------|--------------|--------|-------|
| Pi | `pi` | jsonl_file | pi-jsonl-v3 | 0.2.1 | **GA** |
| Claude Code | `claude-code` | jsonl_file | claude-code-jsonl-v1 | 0.2.0 | **GA** |
| Grok | `grok` | jsonl_file | grok-events-v1, grok-chat-history-v1 | 0.2.1 | **GA** (usage tick scale provisional; pairs `call_id` or `tool_call_id`) |
| OpenCode | `opencode` | sqlite_db | opencode-sqlite-v1:* | 0.2.1 | **GA** (parts depth may quarantine unresolved rows; reads v1 tables and the OpenCode 2 `session_v2`/`session_message` tables, which may be the only tables in a harness-relay bot database; `session_v2.parent_id` is the session parent) |
| Codex | `codex` | jsonl_file | codex-rollout-v1 | 0.2.2 | **Supported** (shallow session model; also pairs `custom_tool_call` and `tool_search_call`; `forked_from_id` stays unlinked) |
| Hermes | `hermes` | sqlite_db | hermes-state-v1:schema=* | 0.2.1 | **Supported** (sessions/messages only; REAL clocks; FTS never ingested) |
| OpenClaw | `openclaw` | sqlite_db, jsonl_file | openclaw-sqlite-v1, openclaw-jsonl-v3 | 0.2.0 | **Supported** (fixture contract; no session store was present under `~/.openclaw` on 2026-10-20) |
| Goose | `goose` | sqlite_db | goose-sessions-v1 | 0.2.1 | **Supported** (sessions/messages only; `toolCall.value.name`; `toolResult.status`; unix-second clocks; recipe JSON is not read; `sub_agent` is not a parent) |
| Prime | `prime` | jsonl_file | prime-jsonl-v1 | 0.2.1 | **Supported** (`parentId` is an event parent; tool status is `message.details.status`; sessions and sessions-archive only) |
| Pi Durable | `pi-durable` | sqlite_db | pi-durable-sqlite-v1 | 0.2.1 | **Supported** (numeric conversation ids; root native id is the source file stem; `parent.conversationId` is the branch; `owner` is not a subagent) |
| dsh | `dsh` | jsonl_file | dsh-session-jsonl-v3 | 0.2.1 | **Supported** (writer format v4; fingerprint name stays `dsh-session-jsonl-v3`; highest generation only; checksummed `.jsonl.zstd` decoded; `.zst` and gzip skipped; header `parentSession` is not `parent_session_id`) |

> StarTrace support was removed after v1.0.0. Historical release/audit docs that
> mention it, or that still say Experimental for a provider, describe the code
> as it was then and are not rewritten.

## Class definitions

| Class | Meaning |
|-------|---------|
| **GA** | Frozen v1.0.0 class: Pi, Claude Code, Grok, and OpenCode. The 2026-10-15 live dogfood stamps are Pi 1.0.2 print JSON and Grok 1.0.52 headless JSON. Claude Code and OpenCode stay in this class and were not re-qualified on 2026-10-20. Suitable for default examples. A later parser bump does not move this stamp. |
| **Supported** | Production contract for the named installed version: fixture conformance, a schema check (column and key names only), and the limits in the class column. Not the GA dogfood set. A `--version` line alone is not this check. |

The Experimental provider class is retired. Historical v1.0.0 release notes still
use that word for the freeze as it stood then.

## Conventional discovery roots

| Provider | Typical paths |
|----------|----------------|
| Pi | `~/.pi/agent/sessions/**/*.jsonl` |
| Claude Code | `~/.claude/projects/**/*.jsonl` |
| Codex | `~/.codex/**/rollout-*.jsonl` |
| Grok | `~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl` |
| OpenCode | `~/.local/share/opencode/opencode.db`, plus each harness-relay bot store at `<assistant_root>/.home/.local/share/opencode` or `<assistant_root>/.local/share/opencode` when `~/.harness-relay/bots/*.toml` sets `assistant_root` and that directory exists. See [Harness parity](HARNESS_PARITY.md). |
| Hermes | `~/.hermes/state.db` |
| OpenClaw | `~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl`, plus `<assistant_root>/.openclaw` and an absolute `[openclaw] state_dir` when a harness-relay bot profile names that directory and it exists |
| Goose | `~/.local/share/goose/sessions/sessions.db` |
| Prime | `~/.prime/agent/sessions/**/*.jsonl`, `~/.prime/agent/sessions-archive/**/*.jsonl` |
| Pi Durable | `~/.harness-relay/pi-durable/sessions/*.sqlite`, plus `<assistant_root>/.harness-relay/pi-durable/sessions` when a harness-relay bot profile names that root and the directory exists |
| dsh | `~/.dsh/sessions/<project>/<session>/session.jsonl` or `session.vN.jsonl`, plain or `.jsonl.zstd`, highest generation only. Also `<home>/sessions` when a bot profile's `[dsh] home` exists and that `sessions` directory exists. |

## Privacy notes

Fixtures under `fixtures/providers/` are synthetic. Live ingest may contain secrets — never commit real sessions. Hermes FTS tables are never ingested as content.

## Honesty

A schema check is not live dogfood. Supported providers carry the limits in this
table. They are not the GA class and must not be described as the v1.0.0 dogfood
set. The gateway map names the same eleven harness ids, with `claude` as an
alias of `claude-code`. `generic_cli` is not a provider. The installed
gateway process is unchanged until that binary is replaced, and it does not
call trace-vault unless `[context]` is enabled. Named versions and what each
check saw are in [Harness parity](HARNESS_PARITY.md).
