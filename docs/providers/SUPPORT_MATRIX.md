# Provider support matrix (M2)

Generated from adapter capability manifests. Do not hand-edit provider lists without updating `tv-adapters` code.

| Provider | Adapter | Source kinds | Fingerprints | Parser |
|----------|---------|--------------|--------------|--------|
| Pi | `pi` | jsonl_file | pi-jsonl-v3 | 0.2.0 |
| Claude Code | `claude-code` | jsonl_file | claude-code-jsonl-v1 | 0.2.0 |
| Codex | `codex` | jsonl_file | codex-rollout-v1 | 0.2.0 |
| Grok | `grok` | jsonl_file | grok-events-v1, grok-chat-history-v1 | 0.2.0 |
| OpenCode | `opencode` | sqlite_db | opencode-sqlite-v1:* | 0.2.0 |
| Hermes | `hermes` | sqlite_db | hermes-state-v1:schema=* | 0.2.0 |
| OpenClaw | `openclaw` | sqlite_db, jsonl_file | openclaw-sqlite-v1, openclaw-jsonl-v3 | 0.2.0 |
| StarTrace | `startrace` | sqlite_db | startrace-journal-v1-event-v1-binary | 0.4.0 |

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

## Alpha note
Support claims are **fixture-backed only** (alpha). Not a production support matrix.
Live schema drift may report partial/unknown. Do not advertise all eight as fully supported.
