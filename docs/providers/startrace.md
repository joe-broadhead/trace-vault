# Provider: StarTrace

| Field | Value |
|-------|--------|
| Adapter | `startrace` |
| Source kind | `sqlite_db` |
| Fingerprint | `startrace-journal-v1-event-v3` |
| Parser | `0.2.0` |
| Fixtures | `journal.sqlite3` (good), `journal-corrupt.sqlite3` (quarantine) |
| Support state | **tested** (hash-chain + corrupt path) |

## Discovery
`**/.star-trace/sessions/**/journal.sqlite3`.

## Semantics
- Journal schema integrity / event-v3 lifecycle
- Hash-chain failures → **quarantine** (raw retained)
- Evaluator receipts are evidence, not independent truth claims

## Conformance
`trace-vault conformance` includes startrace suite with abandoned-attempt coverage.
