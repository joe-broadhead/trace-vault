# Provider: Codex

| Field | Value |
|-------|--------|
| Adapter | `codex` |
| Source kind | `jsonl_file` |
| Fingerprint | `codex-rollout-v1` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/codex/rollout.jsonl` |
| Support state | **tested** (fixture ingest + normalize) |

## Discovery
`~/.codex/**/rollout-*.jsonl` or path contains `codex`.

## Semantics
- Rollout event stream; payload nested under `payload`
- Unknown event types retained as raw with best-effort native_type
- The capability manifest does not claim native branches or subagents. The session parent is empty. Tool call and result rows are paired. The session model stays shallow.
