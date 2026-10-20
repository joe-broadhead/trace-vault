# Provider: Grok

| Field | Value |
|-------|--------|
| Adapter | `grok` |
| Source kinds | `jsonl_file` |
| Fingerprints | `grok-events-v1`, `grok-chat-history-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/grok/events.jsonl` |
| Support state | **tested** (local sessions and exported cloud traces) |

## Discovery
`~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl`.

## Notes
Local session files are primary. Exported cloud traces may differ in schema; every parseable line is ingested with the `complete` state (the Grok adapter never emits `partial`).

The capability manifest does not claim subagents. Tool call and result rows are paired when `call_id` is present.

## Usage / costs
- Session identity: nested `params.sessionId` / `_meta.sessionId`, then session directory name, then `src:<source.id>` (never global `default`).
- Token fields: camelCase `inputTokens` / `outputTokens` / `cachedReadTokens` / `reasoningTokens`; per-model under `modelUsage`.
- **Native cost:** `costUsdTicks` is converted as `ticks / 1e9` → USD. This scale is **provisional** (inferred from live magnitudes; not confirmed against an official Grok billing doc in-repo). `usage_records.metadata_json` sets `native_cost_confidence=provisional`.
- **Estimated cost:** from vault `pricing_snapshots` seed rates — approximate only.
