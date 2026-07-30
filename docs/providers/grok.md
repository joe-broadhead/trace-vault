# Provider: Grok

| Field | Value |
|-------|--------|
| Adapter | `grok` |
| Source kinds | `jsonl_file` |
| Fingerprints | `grok-events-v1`, `grok-chat-history-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/grok/events.jsonl` |
| Support state | **tested** (local sessions); optional exported-trace enrichment is partial |

## Discovery
`~/.grok/sessions/**/events.jsonl`, `chat_history.jsonl`.

## Notes
Local session files are primary. Exported cloud traces may differ in schema → **partial** until fingerprint matches fixtures.
