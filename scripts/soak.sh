#!/usr/bin/env bash
# Accelerated scheduled-ingest soak (fixture-backed, no private user data).
# Simulates multi-cycle incremental ingest + verify + rebuild under churn.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
CYCLES="${SOAK_CYCLES:-50}"
VAULT="${SOAK_VAULT:-$(mktemp -d /tmp/tv-soak.XXXXXX)}"
REPORT="${SOAK_REPORT:-$ROOT/dist/soak-report.json}"
BIN="${TRACE_VAULT_BIN:-$ROOT/target/release/trace-vault}"

if [[ ! -x "$BIN" ]]; then
  cargo build --locked --release -p tv-cli
  BIN="$ROOT/target/release/trace-vault"
fi

mkdir -p "$(dirname "$REPORT")"
echo "==> soak vault=$VAULT cycles=$CYCLES"
"$BIN" --vault "$VAULT" init
START=$(date +%s)
failures=0
for i in $(seq 1 "$CYCLES"); do
  "$BIN" --vault "$VAULT" ingest --root fixtures/providers >/dev/null || failures=$((failures + 1))
  if (( i % 10 == 0 )); then
    "$BIN" --vault "$VAULT" verify >/dev/null || failures=$((failures + 1))
    "$BIN" --vault "$VAULT" rebuild >/dev/null || failures=$((failures + 1))
  fi
done
"$BIN" --vault "$VAULT" verify
STATUS=$("$BIN" --json --vault "$VAULT" status)
END=$(date +%s)
python3 - "$REPORT" "$VAULT" "$CYCLES" "$failures" "$START" "$END" "$STATUS" <<'PY'
import json,sys
report,vault,cycles,failures,start,end,status_s = sys.argv[1:8]
status = json.loads(status_s)
out = {
  "kind": "accelerated_soak",
  "vault": vault,
  "cycles": int(cycles),
  "failures": int(failures),
  "duration_sec": int(end) - int(start),
  "status": status,
  "passed": int(failures) == 0,
  "note": "Fixture-backed accelerated soak; not a multi-week human dogfood log.",
}
with open(report,"w") as f:
  json.dump(out,f,indent=2)
print(json.dumps(out,indent=2))
sys.exit(0 if out["passed"] else 1)
PY
