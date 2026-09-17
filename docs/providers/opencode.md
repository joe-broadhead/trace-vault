# Provider: OpenCode

| Field | Value |
|-------|--------|
| Adapter | `opencode` |
| Source kind | `sqlite_db` |
| Fingerprint family | `opencode-sqlite-v1:*` (tableset-derived) |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/opencode/opencode.db` |
| Support state | **tested** (fixture DB batch) |

## Discovery
`~/.local/share/opencode/opencode.db` (filename `opencode.db`).

## Semantics
- Live DB read via **online backup snapshot** (never write native)
- Legacy vs current table layouts may report partial if fingerprint drifts
