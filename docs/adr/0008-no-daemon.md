# ADR 0008 — No required daemon in v0.1

## Decision
v0.1 is single-process CLI. Scheduled ingest uses external cron/launchd/systemd (see runbooks). No network listener.

## Consequences
- Simpler threat model; multi-process safety via exclusive vault.lock
