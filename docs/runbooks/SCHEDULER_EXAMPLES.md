# Scheduler examples

`enroll --commit` is the product installer for the optional external oneshot. The blocks below stay manual examples.

## cron
```cron
*/30 * * * * flock -n /tmp/trace-vault.lock env TRACE_VAULT_DIR=$HOME/.trace-vault $HOME/.cargo/bin/trace-vault ingest --root $HOME/.claude --root $HOME/.codex >>$HOME/.trace-vault/cron.log 2>&1
```

## systemd user timer
Use `Type=oneshot` + `flock` equivalent; do not start overlapping writers.

## launchd
Use `StartInterval` with a wrapper script that exits non-zero on verify failure.
