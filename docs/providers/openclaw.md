# Provider: OpenClaw

| Field | Value |
|-------|--------|
| Adapter | `openclaw` |
| Source kinds | `sqlite_db`, `jsonl_file` |
| Fingerprints | `openclaw-sqlite-v1`, `openclaw-jsonl-v3` |
| Parser | `0.2.0` |
| Fixtures | `fixtures/providers/openclaw/openclaw.sqlite`, `sessions/sess.jsonl` |
| Support state | **tested** (dual path) |

## Discovery
`~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl`.

## Semantics
Legacy JSONL and current SQLite may coexist — both ingested with distinct source objects; no silent preference that drops either.

`subagent_runs` are emitted as sessions and events. There is no paired tool row.
