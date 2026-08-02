# Provider: StarTrace

| Field | Value |
|-------|--------|
| Adapter | `startrace` |
| Source kind | `sqlite_db` |
| Fingerprint | `startrace-journal-v1-event-v1-binary` |
| Parser | `0.4.0` |
| Fixtures | `journal.sqlite3` (good), `journal-corrupt.sqlite3` (quarantine), `journal-upstream-pin.sqlite3` (binary-API capture; see PROVENANCE) |
| Support state | **fixture + conformance green** (hash domain, chain, corrupt quarantine); live smoke optional when journals present |
| Upstream repo | https://github.com/joe-broadhead/star-trace |
| Fixture generator | `scripts/gen_startrace_fixture.py` |

## Discovery
Default glob: `**/.star-trace/sessions/**/journal.sqlite3` (also name-based `journal*.sqlite3` under star-trace paths).

## Semantics
- Session columns: `created_ts_ms`, `updated_ts_ms`, `has_plan`, head/count/byte, `parent_session_id`
- Event columns: `ts_ms`, `schema_version`, BLOB payload/hashes, `entry_id`, `parent_entry_id`
- Hash domain: **`startrace.session.event.v1`** (length-prefixed fields)
- Chain continuity + sequence continuity enforced; session head/count/byte validated
- Exact payload BLOB preserved as raw; session rows retained as raw evidence
- Per-session composite cursor (JSON map); sequence starts at 0; generation-qualified coords (`:gN`)
- Hash/chain failures → quarantine; no canonical emission for quarantine
- Evaluator receipts retained as **evidence** (not independent success claims)
- Unsupported `user_version` ≠ 1 → hard adapter error (no silent coercion)
- Unknown future event payloads kept lossless as raw with partial/unknown parse when applicable

## Integrity tests (in-tree)
- `providers::startrace::tests::fixture_journal_ingests_and_verifies_hashes`
- `providers::startrace::tests::corrupt_journal_quarantines`
- `conformance::tests::all_suites_pass` includes StarTrace suite

## Residual
- Generate fixtures from a **pinned StarTrace binary/commit** when CI can vendor that binary offline
- Opt-in live smoke: `trace-vault ingest --root <workspace> --provider startrace` when operator has `.star-trace/sessions`
