#!/usr/bin/env bash
# Regression gate: JSONL mid-file rewrite must NOT be double-counted as a new
# unique execution (VISION invariants: "copied history is not double-counted as
# unique executions"; "a rewrite of a JSONL mid-file is detectable rather than
# silently absorbed").
#
# This is a KNOWN-RED regression gate on 0.1.0-alpha.4: rewriting a byte in an
# already-consumed region of a JSONL source and re-ingesting currently inflates
# raw_count/event_count/occurrence_count by 1 (a phantom unique execution) and
# surfaces later only as a jsonl_range_issue. See trace-vault issue <TODO>.
#
# Deliberately NOT wired into ci.yml while the defect is open (it would fail the
# build). Re-run manually; it exits non-zero while the defect is present.
# Ref: github.com/joe-broadhead/trace-vault/issues/2 · linear JOE-1973
#
# Usage: TRACE_VAULT_BIN=./target/release/trace-vault scripts/regression-jsonl-rewrite.sh
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
FIXTURE=fixtures/reference/rewrite-doublecount.jsonl
if [[ ! -f "$FIXTURE" ]]; then
  echo "fixture missing: $FIXTURE" >&2; exit 2
fi
if [[ -z "${TRACE_VAULT_BIN:-}" ]]; then
  cargo build --locked --release -p tv-cli >/dev/null
  TRACE_VAULT_BIN="$ROOT/target/release/trace-vault"
fi
BIN="$TRACE_VAULT_BIN"
VAULT=$(mktemp -d /tmp/tv-regress.XXXXXX)
SRC=$(mktemp -d /tmp/tv-regress-src.XXXXXX)
trap 'rm -rf "$VAULT" "$SRC"' EXIT
cp "$FIXTURE" "$SRC/"

raw_count() { "$BIN" --json --vault "$VAULT" verify | python3 -c "import sys,json; print(json.load(sys.stdin)['raw_count'])"; }

"$BIN" --vault "$VAULT" init >/dev/null
"$BIN" --vault "$VAULT" ingest --root "$SRC" --rebuild >/dev/null
BASELINE=$(raw_count)

# Rewrite ONE content byte in record id=3, keeping id + valid JSON.
sed -i 's/"testing"/"tasting"/' "$SRC/rewrite-doublecount.jsonl"

"$BIN" --vault "$VAULT" ingest --root "$SRC" >/dev/null
AFTER=$(raw_count)

if [[ "$AFTER" -gt "$BASELINE" ]]; then
  echo "REGRESSION FAIL (defect present): JSONL mid-file rewrite was double-counted as a new unique execution (raw_count $BASELINE -> $AFTER)."
  echo "DETECT:inflated baseline=$BASELINE after=$AFTER"
  exit 1
else
  echo "REGRESSION PASS: raw_count unchanged ($BASELINE -> $AFTER); rewrite was not double-counted."
  echo "DETECT:ok baseline=$BASELINE after=$AFTER"
  exit 0
fi
