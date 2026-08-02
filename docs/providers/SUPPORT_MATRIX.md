# Provider support matrix (v1.0.0)

Capability rows are generated from adapter manifests. **GA / experimental**
classification is a product claim freeze (Linear JOE-2165) — do not advertise
all eight as production-supported.

| Provider | Adapter | Source kinds | Fingerprints | Parser | v1.0.0 class |
|----------|---------|--------------|--------------|--------|--------------|
| Pi | `pi` | jsonl_file | pi-jsonl-v3 | 0.2.0 | **GA** |
| Claude Code | `claude-code` | jsonl_file | claude-code-jsonl-v1 | 0.2.0 | **GA** |
| Grok | `grok` | jsonl_file | grok-events-v1, grok-chat-history-v1 | 0.2.0 | **GA** (usage tick scale provisional) |
| OpenCode | `opencode` | sqlite_db | opencode-sqlite-v1:* | 0.2.0 | **GA** (parts depth may quarantine unresolved rows) |
| Codex | `codex` | jsonl_file | codex-rollout-v1 | 0.2.0 | **Experimental** (shallow session model) |
| Hermes | `hermes` | sqlite_db | hermes-state-v1:schema=* | 0.2.0 | **Experimental** (sessions/messages only; FTS never ingested) |
| OpenClaw | `openclaw` | sqlite_db, jsonl_file | openclaw-sqlite-v1, openclaw-jsonl-v3 | 0.2.0 | **Experimental** |
| StarTrace | `startrace` | sqlite_db | startrace-journal-v1-event-v1-binary | 0.4.0 | **Experimental** (upstream pin filled; live coverage still thin) |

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
| OpenCode | `~/.local/share/opencode/opencode.db` |
| Hermes | `~/.hermes/state.db` |
| OpenClaw | `~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl` |
| StarTrace | `**/.star-trace/sessions/**/journal.sqlite3` |

## Privacy notes

Fixtures under `fixtures/providers/` are synthetic. Live ingest may contain secrets — never commit real sessions. Hermes FTS tables are never ingested as content. StarTrace evaluator receipts are evidence, not independent truth claims.

## Honesty

Live schema drift may report partial/unknown. Experimental providers must not be marketed as fully supported in v1.0.0 release notes.
