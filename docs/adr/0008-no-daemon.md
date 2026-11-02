# ADR 0008: No resident process

## Status
Accepted. Amended by [ADR 0011](0011-optional-external-supervisor.md) (an optional OS-scheduled job). The lock statement is **superseded by [ADR 0013](0013-lock-model.md)**.

## Decision
trace-vault is a single-process CLI. Nothing stays resident and nothing listens on the network. Scheduled ingest is a short-lived run started by the OS scheduler (cron, launchd, systemd), either one the operator sets up or the optional job `enroll --commit` installs (ADR 0011). `watch` is a foreground loop the operator starts and stops.

## Consequences
- A simpler threat model: no listener, no service account, no background state.
- Processes coordinate through the vault itself. ~~Multi-process safety via exclusive vault.lock on every open.~~ Superseded by ADR 0013: one writer at a time with a bounded wait, and readers take no lock.
