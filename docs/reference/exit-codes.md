# Exit codes

Every `trace-vault` command exits with one of these codes. `trace-vault --help`
prints the same table, and a test fails if a code in the binary is missing
here.

| Code | Name | Meaning |
|---:|---|---|
| 0 | OK | Success. |
| 1 | Error | The command failed. The message on stderr says why. |
| 2 | Warnings | The command finished, but part of it needs attention (per command below). |
| 3 | Integrity | `verify` found a hard integrity failure, or `encrypt-key --status` found encryption on without a key matching the pinned fingerprint. |
| 4 | Conformance | `conformance` found a failing adapter case. |
| 5 | Not found | `session`, `lineage` or `context-pack`: no session matched, including `<provider>:latest` when that provider has no ingested session. |
| 64 | Usage | The command line did not parse, for example `context-pack` without a selector. Same value as `EX_USAGE` in `sysexits.h`. |
| 75 | Busy | Another process held `vault.lock` for the whole `--lock-timeout`. Retry later or raise `--lock-timeout`. Same value as `EX_TEMPFAIL`. |

`--help` and `--version` exit 0.

## Exit 2, by command

| Command | Exit 2 means |
|---|---|
| `verify` | Incompleteness only, with no hard failure: an open tool call without its result, SQLite rows the provider itself deleted below a high-water mark, or a handoff whose origin session was never ingested. |
| `ingest`, `sync`, `watch --once` | A source failed, or every source found was skipped. The other sources were still ingested. |
| `enroll --commit`, `sync --enrolled` | A source failed, or the derived rebuild failed. Bootstrap stays `in_progress`. |
| `delete` | The database rows are redacted, but removing a blob file is still pending or failed. `deletion_state` in the output says which; the next write retries it. |

## Busy, by command

A write command exits 75 when the lock stays held for the whole
`--lock-timeout`. A few commands treat a busy vault differently:

| Command | When the vault is busy |
|---|---|
| Read commands | Never busy: they take no lock. |
| `sync --enrolled` | Exits 0 and logs `event=lock_busy`. It runs on a schedule, and the next run catches up. |
| `watch` | Skips that pass and tries again after `--interval-secs`. `watch --once` exits 75. |
| `context-pack --refresh` | Prints `warn: refresh skipped: …` and builds the pack from what is already ingested. |
| `enroll --commit` | Exits 75. If the vault became busy during the ingest pass, the policy is already written and the next `sync --enrolled` resumes it. |
| `restore` | Exits 75 when a writer holds the lock of an existing `--to`; nothing is moved. |

## Other cases

- `enroll --commit` exits 1 when the scheduled job could not be installed (2
  if the ingest pass also had errors). The policy is still written.
- `sync` with nothing tracked, and `sync --enrolled` on a vault that is not
  enrolled, print a hint and exit 0.
- `doctor` always exits 0; a vault it cannot open is reported in its output.
