# Provider: StarTrace

| Field | Value |
|-------|--------|
| Adapter | `startrace` |
| Source kind | `sqlite_db` |
| Fingerprint | `startrace-journal-v1-event-v3-binary` |
| Parser | `0.3.0` |
| Fixtures | `journal.sqlite3` (good), `journal-corrupt.sqlite3` (quarantine) |
| Support state | **tested** (binary hash-chain + multi-session cursor + corrupt path) |

## Discovery
`**/.star-trace/sessions/**/journal.sqlite3`.

## Semantics
- Binary schema: `ts_ms`, `schema_version`, BLOB payload/hashes
- Domain-separated length-prefixed event hash (`startrace.event.v3`)
- Per-session composite cursor (JSON map); sequence starts at 0
- Hash-chain failures → **quarantine** raw; no canonical emission for quarantine
- Evaluator receipts retained as raw always; optional canonical projection
- Evaluator receipts are evidence, not independent truth claims

## Conformance
`trace-vault conformance` + unit tests require fixture presence (no silent skip).
