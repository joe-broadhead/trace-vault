# Private live soak (JOE-2166 / formerly JOE-1428)

Accelerated fixture soak: `scripts/soak.sh` / `scripts/dogfood-qualify.sh`  
**Live multi-provider soak (this machine):** `scripts/live-dogfood-step.sh`

## Goals

| Metric | Target |
|--------|--------|
| Ingestion steps | ≥ 500 |
| Active calendar days | ≥ 21 |
| Privacy | metrics NDJSON only — no raw/session text |

## Setup

```bash
cd /path/to/trace-vault
cargo build --release -p tv-cli

export TRACE_VAULT_BIN=$PWD/target/release/trace-vault
export TRACE_VAULT_DIR=$HOME/.trace-vault-dogfood   # dedicated vault
export TV_ROOTS="$HOME/.claude $HOME/.pi $HOME/.grok/memtrace $HOME/.local/share/opencode"
# optional: export TV_PROVIDERS="claude-code pi grok opencode"
export TV_VERIFY_EVERY=10   # full verify every N steps (1 = every step)
export TV_TARGET_RUNS=500
export TV_STATUS_TIMEOUT_SEC=90   # status COUNT(*) holds vault.lock; cap wall time
export TV_LOCK_RETRIES=6          # soft-skip after vault.lock EAGAIN retries (no run_count burn)
# Keep ≥10–20 GiB free on the vault volume — SQLite fails hard with "database or disk is full".
```

## One step (manual or cron)

```bash
./scripts/live-dogfood-step.sh
```

State (local, not for commit):

- `$TRACE_VAULT_DIR/soak-state/run_count`
- `$TRACE_VAULT_DIR/soak-state/metrics.ndjson` — redacted step log
- `$TRACE_VAULT_DIR/soak-state/last-*.json` — last command outputs

## Schedule (launchd example)

`~/Library/LaunchAgents/com.trace-vault.dogfood.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.trace-vault.dogfood</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/bash</string>
    <string>-lc</string>
    <string>cd $HOME/trace-vault &amp;&amp; export TRACE_VAULT_DIR=$HOME/.trace-vault-dogfood TRACE_VAULT_BIN=$HOME/trace-vault/target/release/trace-vault TV_ROOTS=&quot;$HOME/.claude $HOME/.pi $HOME/.grok/memtrace $HOME/.local/share/opencode&quot; TV_VERIFY_EVERY=10 &amp;&amp; ./scripts/live-dogfood-step.sh &gt;&gt;$HOME/.trace-vault-dogfood/soak-state/launchd.log 2&gt;&amp;1</string>
  </array>
  <key>StartInterval</key><integer>3600</integer>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
```

```bash
launchctl load ~/Library/LaunchAgents/com.trace-vault.dogfood.plist
```

Cron alternative (hourly):

```cron
0 * * * * cd $HOME/trace-vault && TRACE_VAULT_DIR=$HOME/.trace-vault-dogfood TV_ROOTS="..." ./scripts/live-dogfood-step.sh >>$HOME/.trace-vault-dogfood/soak-state/cron.log 2>&1
```

## Progress check

```bash
wc -l ~/.trace-vault-dogfood/soak-state/metrics.ndjson
tail -n 3 ~/.trace-vault-dogfood/soak-state/metrics.ndjson | python3 -m json.tool
cat ~/.trace-vault-dogfood/soak-state/run_count
du -sh ~/.trace-vault-dogfood
```

## Concurrency

Steps take a `flock` on `soak-state/step.lock`. If launchd fires while a prior step
is still verifying, the new invocation **skips** (exit 0, metrics line
`skipped:true`) instead of failing on vault lock.

## First-run notes

Run 1 is a cold multi-provider ingest and can take 1+ hours and produce
`ingest_rc` non-zero if some sources report `completedwitherrors` (partial
provider issues). Verify exit **2** means incompleteness only (open tools /
sparse HWM); exit **3** is hard integrity failure.

## Verify exit codes (soak)

| Code | Meaning |
|------|---------|
| 0 | clean |
| 2 | incompleteness (open tools, HWM past deleted tip rows proven by native snapshot, etc.) |
| 3 | hard integrity failure |
| 1 | operational error (ingest/binary) |

Sparse OpenCode rowids (source deletes while HWM advances) are **exit 2**, not 3.

## Fixture accelerated soak

```bash
SOAK_CYCLES=50 ./scripts/soak.sh
./scripts/dogfood-qualify.sh
```
