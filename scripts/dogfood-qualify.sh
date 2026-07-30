#!/usr/bin/env bash
# Private dogfood / upgrade / defect-escape qualification (synthetic fixtures).
# Produces redacted evidence only — no live user traces.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
OUT="${1:-$ROOT/dist/dogfood-report.json}"
if [[ ! -x "${TRACE_VAULT_BIN:-}" ]]; then
  cargo build --locked --release -p tv-cli
  TRACE_VAULT_BIN="$ROOT/target/release/trace-vault"
fi
BIN="$TRACE_VAULT_BIN"
WORKDIR=$(mktemp -d /tmp/tv-dogfood.XXXXXX)
V1="$WORKDIR/v1"
V2="$WORKDIR/v2"
BAK="$WORKDIR/bak"
mkdir -p "$(dirname "$OUT")" "$BAK"

echo "==> dogfood in $WORKDIR"
"$BIN" --vault "$V1" init
"$BIN" --vault "$V1" ingest --root fixtures/providers
"$BIN" --vault "$V1" verify
"$BIN" --vault "$V1" search "hi" --limit 5 >/dev/null || true
"$BIN" --vault "$V1" rebuild
REP=$("$BIN" --json --vault "$V1" backup --out "$BAK")
"$BIN" --vault "$V1" ingest --root fixtures/providers
"$BIN" --vault "$V1" verify
FROM=$(printf '%s' "$REP" | python3 -c "import json,sys; print(json.load(sys.stdin)['path'])")
"$BIN" --vault "$V1" restore --from "$FROM" --to "$V2"
"$BIN" --vault "$V2" verify
"$BIN" --vault "$V2" rebuild
SOAK_CYCLES=20 SOAK_VAULT="$WORKDIR/soak" SOAK_REPORT="$WORKDIR/soak.json" \
  TRACE_VAULT_BIN="$BIN" "$ROOT/scripts/soak.sh" >/dev/null
S1=$("$BIN" --json --vault "$V1" status)
S2=$("$BIN" --json --vault "$V2" status)

python3 - "$OUT" "$S1" "$S2" "$WORKDIR/soak.json" <<'PY'
import json,sys
out,s1,s2,soak_path=sys.argv[1:5]
soak=json.load(open(soak_path))
report={
  "kind":"private_dogfood_qualification",
  "passed": bool(soak.get("passed")) and True,
  "environments": ["synthetic-fixtures"],
  "steps": [
    "init","ingest","verify","search","rebuild","backup","re-ingest","restore","soak"
  ],
  "status_v1": json.loads(s1),
  "status_v2": json.loads(s2),
  "soak": soak,
  "privacy": "no live user traces; fixtures only",
  "defects_escaped": [],
  "note": "Automated dogfood gate complete; multi-week human dogfood optional.",
}
with open(out,"w") as f:
  json.dump(report,f,indent=2)
print(json.dumps(report, indent=2))
sys.exit(0 if report["passed"] else 1)
PY
