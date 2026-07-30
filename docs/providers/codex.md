# Provider: Codex

| Field | Value |
|-------|--------|
| Adapter | `codex` |
| Source kind | `jsonl_file` |
| Fingerprint | `codex-rollout-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/codex/rollout.jsonl` |
| Support state | **tested** (fixture ingest + normalize) |

## Discovery
`~/.codex/**/rollout-*.jsonl` or path contains `codex`.

## Semantics
- Rollout event stream; payload nested under `payload`
- Unknown event types retained as raw with best-effort native_type
