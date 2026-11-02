# Provider: Codex

| Field | Value |
|-------|--------|
| Adapter | `codex` |
| Source kind | `jsonl_file` |
| Fingerprint | `codex-rollout-v1` |
| Parser | `0.2.2` |
| Fixture | `fixtures/providers/codex/rollout.jsonl` |
| Support state | **Supported** (fixture ingest + normalize) |

## Discovery
`~/.codex/sessions/**/*.jsonl` and `~/.codex/archived_sessions/**/*.jsonl`.
Outside a `.codex` store, a `rollout-*.jsonl` name or a path below the walk root
that contains `codex`.

## Semantics
- Rollout event stream; payload nested under `payload`
- Unknown event types retained as raw with best-effort native_type
- The capability manifest does not claim native branches or subagents. The session parent is empty. The session model stays shallow.
- Tool rows pair on `payload.call_id` for `function_call`, `custom_tool_call`, and `tool_search_call` (and their output rows). The committed fixture uses `function_call`. `forked_from_id` and sqlite `thread_spawn_edges` stay unlinked.
- The user's prompt is a `user` message item or a `user_message` event. Injected
  `<user_instructions>`, `<environment_context>`, `<INSTRUCTIONS>`, and
  `# AGENTS.md instructions` messages are not, so they never carry a handoff marker.
- Schema check on 2026-10-20 against codex-cli 0.162.1. `--version` still printed 0.162.1 on 2026-10-21. This is not the GA dogfood set.
