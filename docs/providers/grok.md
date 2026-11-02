# Provider: Grok

| Field | Value |
|-------|--------|
| Adapter | `grok` |
| Source kinds | `jsonl_file` |
| Fingerprints | `grok-events-v1`, `grok-chat-history-v1` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/grok/events.jsonl` |
| Support state | **tested** (local sessions and exported cloud traces) |

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl`.

## Notes
Local session files are primary. Exported cloud traces may differ in schema; every parseable line is ingested with the `complete` state (the Grok adapter never emits `partial`).

The capability manifest does not claim subagents. Tool call and result rows pair on `call_id` or `tool_call_id`. Grok 1.0.50 events use `tool_started` / `tool_completed` and chat history uses `assistant.tool_calls`. The committed fixture still uses `type: tool_call` plus `call_id`. `updates.jsonl` parent ids are not linked. `session_search.sqlite` is not read. The GA dogfood cell remains Grok 1.0.52 on 2026-10-15. The binary checked on 2026-10-20, and still reported on 2026-10-21, is 1.0.50 (`c58f321264ba`).

## Usage / costs
- Session identity: nested `params.sessionId` / `_meta.sessionId`, then session directory name, then `src:<source.id>` (never global `default`).
- Token fields: camelCase `inputTokens` / `outputTokens` / `cachedReadTokens` / `reasoningTokens`; per-model under `modelUsage`.
- **Native cost:** `costUsdTicks` is converted as `ticks / 1e9` → USD. This scale is **provisional** (inferred from live magnitudes; not confirmed against an official Grok billing doc in-repo). `usage_records.metadata_json` sets `native_cost_confidence=provisional`.
- **Estimated cost:** from vault `pricing_snapshots` seed rates — approximate only.
