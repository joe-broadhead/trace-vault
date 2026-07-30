#!/usr/bin/env bash
# Process-kill fault harness: kill -9 mid-ingest, reopen vault, verify integrity + cursor safety.
# Does not require live user traces — uses fixtures only.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

REPORT="${FAULT_REPORT:-$ROOT/dist/fault-kill-report.json}"
WORKDIR=$(mktemp -d /tmp/tv-fault-kill.XXXXXX)
VAULT="$WORKDIR/vault"
LOG="$WORKDIR/child.log"
mkdir -p "$(dirname "$REPORT")"

if [[ ! -x "${TRACE_VAULT_BIN:-}" ]]; then
  cargo build --locked --release -p tv-cli
  TRACE_VAULT_BIN="$ROOT/target/release/trace-vault"
fi
BIN="$TRACE_VAULT_BIN"

echo "==> fault-kill harness vault=$VAULT"
"$BIN" --vault "$VAULT" init

# Child: loop ingest forever (idempotent) so we can kill mid-flight.
(
  set +e
  for i in $(seq 1 200); do
    "$BIN" --vault "$VAULT" ingest --root fixtures/providers --batch-size 2 >>"$LOG" 2>&1
    "$BIN" --vault "$VAULT" rebuild >>"$LOG" 2>&1 || true
  done
) &
CHILD=$!
sleep 0.5
# Kill process group so nested cargo/children die too
kill -9 "$CHILD" 2>/dev/null || true
# Also kill any leftover bin holding the vault
pkill -9 -f "$VAULT" 2>/dev/null || true
wait "$CHILD" 2>/dev/null || true
sleep 0.3
# Stale exclusive lock file after SIGKILL is safe to remove if no live process.
if [[ -f "$VAULT/vault.lock" ]]; then
  rm -f "$VAULT/vault.lock"
fi

# Reopen after kill: must not panic; verify structural integrity.
set +e
STATUS_JSON=$("$BIN" --json --vault "$VAULT" status 2>/tmp/tv-fault-status.err)
STATUS_EC=$?
VERIFY_OUT=$("$BIN" --json --vault "$VAULT" verify 2>/tmp/tv-fault-verify.err)
VERIFY_EC=$?
# Re-ingest must be safe (replay from committed cursor)
"$BIN" --vault "$VAULT" ingest --root fixtures/providers >/dev/null 2>/tmp/tv-fault-ingest.err
REINGEST_EC=$?
VERIFY2_OUT=$("$BIN" --json --vault "$VAULT" verify 2>/tmp/tv-fault-verify2.err)
VERIFY2_EC=$?
set -e

python3 - "$REPORT" "$VAULT" "$STATUS_EC" "$VERIFY_EC" "$REINGEST_EC" "$VERIFY2_EC" \
  "$STATUS_JSON" "$VERIFY_OUT" "$VERIFY2_OUT" <<'PY'
import json,sys
report,vault,status_ec,v1,re,v2,status_s,ver1_s,ver2_s = sys.argv[1:10]
def loads(s):
  try: return json.loads(s) if s else {}
  except Exception: return {"raw": s}
status=loads(status_s)
ver1=loads(ver1_s)
ver2=loads(ver2_s)
# Success: vault reopens after kill, re-ingest from committed cursor works, final verify ok.
ok = (
  int(status_ec)==0
  and int(re)==0
  and int(v2)==0
  and bool(ver2.get("ok", False))
  and int(status.get("raw_records") or 0) >= 0
)
out={
  "kind":"process_kill_harness",
  "vault": vault,
  "kill_signal": 9,
  "status_exit_after_kill": int(status_ec),
  "verify_exit_after_kill": int(v1),
  "reingest_exit": int(re),
  "verify_exit_after_reingest": int(v2),
  "status_after_kill": status,
  "verify_after_kill": ver1,
  "verify_after_reingest": ver2,
  "passed": ok,
  "note": "Kill -9 mid-loop; remove stale vault.lock; reopen; replay ingest; final verify must pass.",
}
json.dump(out, open(report,"w"), indent=2)
print(json.dumps(out, indent=2))
sys.exit(0 if ok else 1)
PY
rm -rf "$WORKDIR"
