# Provider: Hermes

| Field | Value |
|-------|--------|
| Adapter | `hermes` |
| Source kind | `sqlite_db` |
| Fingerprint | `hermes-state-v1:schema=*` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/hermes/state.db` |
| Support state | **Supported** (sessions/messages tables) |

## Discovery
`~/.hermes/state.db` only (not arbitrary Hermes DBs).

## Critical policy
**Never ingest Hermes FTS tables as content.** Adapter queries `sessions` / `messages` only — FTS is a native projection, not a second source of truth.

The capability manifest claims branches only. `parent_session_id` is the session parent. Tool fields stay on the message payload. There is no paired tool row and no subagent table.

Hermes v0.21.6 (local `f86276d2ebcc`, dirty) stores `started_at`, `ended_at`, and `messages.timestamp` as REAL. Unix seconds and milliseconds become RFC3339 UTC. Other numbers stay decimal. Text fixtures stay text. The schema check on 2026-10-20 is not the GA dogfood set.
