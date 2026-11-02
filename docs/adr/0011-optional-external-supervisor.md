# ADR 0011: Optional external supervisor

## Status
Accepted. Amends [ADR 0008](0008-no-daemon.md). Amended: a resumed bootstrap
completes through `sync --enrolled`.

## Decision
`enroll --commit` may install the optional external oneshot that ADR 0008 already allowed as a runbook (cron, launchd, or systemd). It does not reverse 0008. Installing the binary still does nothing: no unit, no ingest, no telemetry, no network. The supervisor is absent until a successful unit install. The default interval is 60 seconds. The minimum is 15.

## Consequences
- macOS installs a per-user LaunchAgent with `RunAtLoad` false and no `KeepAlive`.
- The Linux user timer stops at logout because lingering is out of scope.
- Windows installs no unit and prints a Task Scheduler note.
- `unenroll` stops the unit when one is recorded and deletes the policy file, `enrollment-attempts.json` and the supervisor logs, not the evidence.
- `enroll --commit` writes `enrollment.json` with `bootstrap: in_progress` before the pass and installs the unit before that pass. `bootstrap` becomes `complete` after a pass over every enrolled root exits 0: that first pass, or a later `sync --enrolled` (without `--root`) that resumes it. A failed pass leaves it `in_progress`. A file that omits `bootstrap` is complete.
- Enrolled roots are re-resolved from `enrollment.json` on every run and are not recorded as tracked roots, so an enrolled vault refreshes with `sync --enrolled`. A conventional or bot root is read only by its own provider's adapter; a root the vault already tracked, or one passed with `--root`, is classified file by file.
- The job treats a busy vault as a skipped run: `sync --enrolled` exits 0 and logs `lock_busy` ([ADR 0013](0013-lock-model.md)).
- Optional `provider_intervals` does not change the unit interval. `sync --enrolled` skips a listed provider until that many seconds after its last attempt. The attempt time is `enrollment-attempts.json` beside the vault, not a row in `vault.sqlite3`. An empty map keeps the single global interval.
