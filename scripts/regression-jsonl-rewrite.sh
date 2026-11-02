#!/usr/bin/env bash
# Regression gate: a JSONL mid-file rewrite must NOT be double-counted as a new
# unique execution (VISION invariants: "copied history is not double-counted as
# unique executions"; "a rewrite of a JSONL mid-file is detectable rather than
# silently absorbed").
#
# Expected behavior (fixed): rewriting a byte in an already-consumed region and
# re-ingesting quarantines the rewritten record as `jsonl_mid_file_rewrite` —
# event_count / occurrence_count stay unchanged (no phantom execution), while the
# anomaly is explicit (quarantine_count=1) and the original sealed raw is preserved.
#
# Usage: TRACE_VAULT_BIN=./target/release/trace-vault scripts/regression-jsonl-rewrite.sh
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
FIXTURE=fixtures/reference/rewrite-doublecount.jsonl
if [[ ! -f "$FIXTURE" ]]; then
  echo "fixture missing: $FIXTURE" >&2; exit 2
fi
source "$ROOT/scripts/lib/common.sh"
ensure_bin
VAULT=$(mktemp -d /tmp/tv-regress.XXXXXX)
SRC=$(mktemp -d /tmp/tv-regress-src.XXXXXX)
trap 'rm -rf "$VAULT" "$SRC"' EXIT
cp "$FIXTURE" "$SRC/"

vjson() { "$BIN" --json --vault "$VAULT" verify; }
field() { python3 -c "import sys,json; print(json.load(sys.stdin)['$1'])"; }

"$BIN" --vault "$VAULT" init >/dev/null
# The fixture belongs to no provider: read it with the generic reference adapter.
"$BIN" --vault "$VAULT" ingest --root "$SRC" --include-unrecognized --rebuild >/dev/null
BASE_EVENT=$(vjson | field event_count)
BASE_OCC=$(vjson | field occurrence_count)

# Rewrite ONE content byte in record id=3, keeping id + valid JSON.
# `-i.bak` + `rm` is the portable form: BSD sed requires a suffix argument to
# `-i` (macOS), GNU sed accepts the same spelling.
sed -i.bak 's/"testing"/"tasting"/' "$SRC/rewrite-doublecount.jsonl"
rm -f "$SRC/rewrite-doublecount.jsonl.bak"
"$BIN" --vault "$VAULT" ingest --root "$SRC" --include-unrecognized >/dev/null

AFTER_EVENT=$(vjson | field event_count)
AFTER_OCC=$(vjson | field occurrence_count)
QUAR=$(vjson | field quarantine_count)

echo "DETECT:event=$BASE_EVENT->$AFTER_EVENT occ=$BASE_OCC->$AFTER_OCC quarantine=$QUAR"

if [[ "$AFTER_EVENT" -gt "$BASE_EVENT" || "$AFTER_OCC" -gt "$BASE_OCC" ]]; then
  echo "REGRESSION FAIL: mid-file rewrite was double-counted as a new unique execution (event $BASE_EVENT->$AFTER_EVENT, occ $BASE_OCC->$AFTER_OCC)."
  exit 1
fi
if [[ "$QUAR" -lt 1 ]]; then
  echo "REGRESSION FAIL: mid-file rewrite was NOT quarantined (quarantine_count=$QUAR); it must be an explicit anomaly."
  exit 1
fi
echo "REGRESSION PASS: occurrences/events unchanged ($BASE_EVENT->$AFTER_EVENT); rewrite quarantined (count=$QUAR); no phantom unique execution."
exit 0
