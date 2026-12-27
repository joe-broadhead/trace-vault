# Scheduler examples

`enroll --commit` writes `enrollment.json` and, unless `--no-supervisor` is set, writes a `launchd` plist (macOS) or `systemd` user unit (Linux) under `<vault>/service/` (not auto-enabled). Two separate mechanisms exist in `enroll`:

- **`--provider-interval provider=seconds`** (repeatable, minimum `15`): validated and recorded under `provider_intervals` in `enrollment.json` as per-provider scheduling policy. Note that `sync --enrolled` in Blood `0.0.25` currently reads `roots`, `exclude_roots`, and `providers` from `enrollment.json` and does not apply per-provider skipping.
- **`enrollment-attempts.json`**: tracks failed `enroll --commit` attempts (mode `0600`) and throttles further `enroll --commit` calls after `5` failures within a `10`-minute window. Clear it with `enroll --reset-attempts` (or wait for the window to expire).

The blocks below stay manual examples using the built Blood `0.0.25` binary (`./tv/trace-vault`, or wherever you installed it on `PATH`).

## cron
```cron
*/30 * * * * flock -n /tmp/trace-vault.lock env TRACE_VAULT_DIR=$HOME/.trace-vault /path/to/trace-vault ingest --root $HOME/.claude --root $HOME/.codex >>$HOME/.trace-vault/cron.log 2>&1
```

## systemd user timer
Use `Type=oneshot` + `flock` equivalent; do not start overlapping writers.

## launchd
Use `StartInterval` with a wrapper script that exits non-zero on verify failure.
