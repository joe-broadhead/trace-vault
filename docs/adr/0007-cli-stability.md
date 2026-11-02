# ADR 0007: CLI and structured output stability

## Status
Accepted. Amended: one exit-code table for every command, a distinct busy code, and NDJSON as one element per line.

## Decision
- The CLI has human, `--json` and `--ndjson` output. `--json` prints one pretty-printed document. `--ndjson` prints one compact JSON value per line: a command that returns a list prints one element per line, any other command one line. The two flags are exclusive.
- Exit codes are stable and shared by every command:

| Code | Meaning |
|---:|---|
| 0 | Success. |
| 1 | Error. |
| 2 | Finished with warnings: `verify` incompleteness; a source error, or every source skipped, in `ingest`, `sync`, `watch --once` and `enroll --commit`; a failed derived rebuild in an enrolled pass; a blob removal still pending or failed after `delete`. |
| 3 | `verify` hard integrity failure, or `encrypt-key --status` with encryption on and no key matching the pinned fingerprint. |
| 4 | `conformance` failure. |
| 5 | No session matched (`session`, `context-pack`, including `<provider>:latest` with none). |
| 64 | Usage error (`EX_USAGE`). |
| 75 | Vault busy: another process held `vault.lock` for the whole `--lock-timeout` (`EX_TEMPFAIL`). Retry. |

- A scheduled command treats busy as a skipped run: `sync --enrolled` exits 0 and logs `lock_busy`.
- Removing or renaming a top-level JSON field, or changing an exit code's meaning, is a breaking change.

## Consequences
- Scripts and harness-relay can distinguish "retry later" (75) from "failed" (1) and "nothing matched" (5).
- The table is the [exit-code reference](../reference/exit-codes.md); a test fails when a code in the binary is missing from it.
