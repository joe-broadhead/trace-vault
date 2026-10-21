# ADR 0011 — Optional external supervisor

## Decision
`enroll --commit` may install the optional external oneshot that ADR 0008 already allowed as a runbook (cron, launchd, or systemd). It does not reverse 0008. Installing the binary still does nothing: no unit, no ingest, no telemetry, no network. The supervisor is absent until a successful unit install. The default interval is 60 seconds. The minimum is 15.

## Consequences
- macOS installs a per-user LaunchAgent with `RunAtLoad` false and no `KeepAlive`.
- The Linux user timer stops at logout because lingering is out of scope.
- Windows installs no unit and prints a Task Scheduler note.
- `unenroll` stops the unit when one is recorded and deletes the policy file, not the evidence.
