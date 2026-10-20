# Provider: Hermes

| Field | Value |
|-------|--------|
| Adapter | `hermes` |
| Source kind | `sqlite_db` |
| Fingerprint | `hermes-state-v1:schema=*` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/hermes/state.db` |
| Support state | **tested** (sessions/messages tables) |

## Discovery
`~/.hermes/state.db` only (not arbitrary Hermes DBs).

## Critical policy
**Never ingest Hermes FTS tables as content.** Adapter queries `sessions` / `messages` only — FTS is a native projection, not a second source of truth.

The capability manifest claims branches only. `parent_session_id` is the session parent. Tool fields stay on the message payload. There is no paired tool row and no subagent table.
