# Provider: Hermes

| Field | Value |
|-------|--------|
| Adapter | `hermes` |
| Source kind | `sqlite_db` |
| Fingerprint | `hermes-state-v1:schema=*` |
| Parser | `0.2.2` |
| Fixture | `fixtures/providers/hermes/state.db` |
| Support state | **Supported** (sessions/messages tables) |

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.hermes` when that directory exists. `HERMES_HOME` is also a refresh root when it is a directory and is not the home directory or `/`. A file named `state.db` is hermes. Other Hermes databases whose names are not `state.db` and whose paths do not contain `hermes` are not.

## Critical policy
**Never ingest Hermes FTS tables as content.** Adapter queries `sessions` / `messages` only — FTS is a native projection, not a second source of truth.

Hermes rewrites session rows in place (`ended_at`, counts). Each changed row is found by its content and becomes one new raw observation of its coordinate; unchanged rows are not read again.

The capability manifest claims branches only. `parent_session_id` is the session parent. Tool fields stay on the message payload. There is no paired tool row and no subagent table.

Hermes v0.21.6 (local `f86276d2ebcc`, dirty) stores `started_at`, `ended_at`, and `messages.timestamp` as REAL. Unix seconds and milliseconds become RFC3339 UTC. Other numbers stay decimal. Text fixtures stay text. The session `started_at` and `ended_at` are also the vault session start and end. The schema check on 2026-10-20 is not the GA dogfood set.
