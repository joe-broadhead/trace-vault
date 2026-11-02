# Provider: OpenClaw

| Field | Value |
|-------|--------|
| Adapter | `openclaw` |
| Source kinds | `sqlite_db`, `jsonl_file` |
| Fingerprints | `openclaw-sqlite-v1`, `openclaw-jsonl-v3` |
| Parser | `0.2.1` |
| Fixtures | `fixtures/providers/openclaw/openclaw.sqlite`, `sessions/sess.jsonl` |
| Support state | **Supported** (fixture contract) |

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.openclaw/**/*.sqlite`, `**/sessions/*.jsonl`.

OpenClaw 2026.9.9 (`bcfc888`) was installed on 2026-10-20. `~/.openclaw` held an install and an empty `state/`. No sqlite or JSONL was there to check, so this page does not describe a live schema beyond the fixture contract.

## Semantics
Legacy JSONL and current SQLite may coexist — both ingested with distinct source objects; no silent preference that drops either.

A SQLite row updated in place is found by its content and becomes one new raw observation of its coordinate.

`acp_sessions.created_at` is the start of the session a replay event belongs to. It is read beside the event and is not added to the stored event projection. Replay events and subagent runs carry no time.

`subagent_runs` are emitted as their own sessions and events. The run id is the native session id, and `parent_session_id` is the parent session. There is no paired tool row.
