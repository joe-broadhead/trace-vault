# Provider support matrix (v1.0.0)

Capability rows are hand-curated from the adapter manifests. **GA / experimental**
classification is a product claim freeze (Linear JOE-2165) — do not advertise
every provider as production-supported.

| Provider | Adapter | Source kinds | Fingerprints | Parser | v1.0.0 class |
|----------|---------|--------------|--------------|--------|--------------|
| Pi | `pi` | jsonl_file | pi-jsonl-v3 | 0.2.0 | **GA** |
| Claude Code | `claude-code` | jsonl_file | claude-code-jsonl-v1 | 0.2.0 | **GA** |
| Grok | `grok` | jsonl_file | grok-events-v1, grok-chat-history-v1 | 0.2.0 | **GA** (usage tick scale provisional) |
| OpenCode | `opencode` | sqlite_db | opencode-sqlite-v1:* | 0.2.0 | **GA** (parts depth may quarantine unresolved rows; reads v1 tables and the OpenCode 2 `session_v2`/`session_message` tables, which may be the only tables in a harness-relay bot database) |
| Codex | `codex` | jsonl_file | codex-rollout-v1 | 0.2.1 | **Experimental** (shallow session model) |
| Hermes | `hermes` | sqlite_db | hermes-state-v1:schema=* | 0.2.0 | **Experimental** (sessions/messages only; FTS never ingested) |
| OpenClaw | `openclaw` | sqlite_db, jsonl_file | openclaw-sqlite-v1, openclaw-jsonl-v3 | 0.2.0 | **Experimental** |
| Goose | `goose` | sqlite_db | goose-sessions-v1 | 0.2.0 | **Experimental** (sessions/messages only; recipe JSON is not read; `sub_agent` is not a parent link) |
| Prime | `prime` | jsonl_file | prime-jsonl-v1 | 0.2.0 | **Experimental** (`parentId` is an event parent) |
| Pi Durable | `pi-durable` | sqlite_db | pi-durable-sqlite-v1 | 0.2.0 | **Experimental** (file stem is the native id; separate from Pi) |
| dsh | `dsh` | jsonl_file | dsh-session-jsonl-v3 | 0.2.0 | **Experimental** (uncompressed `session*.jsonl` only; zstd is skipped) |

> StarTrace support was removed after v1.0.0. Historical release/audit docs that
> mention it describe the code as it was then and are not rewritten.

## Class definitions

| Class | Meaning |
|-------|---------|
| **GA** | Fixture conformance + private live dogfood evidence; suitable for default docs examples |
| **Experimental** | Fixture-backed; live/schema depth limited; may quarantine or partial-normalize; not a production support promise |

## Conventional discovery roots

| Provider | Typical paths |
|----------|----------------|
| Pi | `~/.pi/agent/sessions/**/*.jsonl` |
| Claude Code | `~/.claude/projects/**/*.jsonl` |
| Codex | `~/.codex/**/rollout-*.jsonl` |
| Grok | `~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl` |
| OpenCode | `~/.local/share/opencode/opencode.db`, plus each harness-relay bot store at `<assistant_root>/.home/.local/share/opencode` or `<assistant_root>/.local/share/opencode` when `~/.harness-relay/bots/*.toml` sets `assistant_root` and that directory exists. See [Harness parity](HARNESS_PARITY.md). |
| Hermes | `~/.hermes/state.db` |
| OpenClaw | `~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl` |
| Goose | `~/.local/share/goose/sessions/sessions.db` |
| Prime | `~/.prime/agent/sessions/**/*.jsonl`, `~/.prime/agent/sessions-archive/**/*.jsonl` |
| Pi Durable | `~/.harness-relay/pi-durable/sessions/*.sqlite`, plus `<assistant_root>/.harness-relay/pi-durable/sessions` when a harness-relay bot profile names that root and the directory exists |
| dsh | `~/.dsh/storages/**/session*.jsonl` (compressed frames skipped) |

## Privacy notes

Fixtures under `fixtures/providers/` are synthetic. Live ingest may contain secrets — never commit real sessions. Hermes FTS tables are never ingested as content.

## Honesty

Live schema drift may report partial/unknown. Experimental providers must not be marketed as fully supported in v1.0.0 release notes.
