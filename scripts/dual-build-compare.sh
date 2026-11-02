#!/usr/bin/env bash
# Build release binary twice into separate target dirs and compare digests.
# Documents any nondeterminism (paths, timestamps) honestly.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
OUT="${1:-$ROOT/dist/dual-build-report.json}"
mkdir -p "$(dirname "$OUT")"
A=$(mktemp -d /tmp/tv-build-a.XXXXXX)
B=$(mktemp -d /tmp/tv-build-b.XXXXXX)
trap 'rm -rf "$A" "$B"' EXIT
export SOURCE_DATE_EPOCH=1700000000
export CARGO_TERM_COLOR=never
# The release build's flags, so this compares the binary a release ships.
source "$ROOT/scripts/lib/release.sh"
release_build_env

echo "==> build A"
CARGO_TARGET_DIR="$A" cargo build --locked --release -p tv-cli
echo "==> build B"
CARGO_TARGET_DIR="$B" cargo build --locked --release -p tv-cli

BIN_A="$A/release/trace-vault"
BIN_B="$B/release/trace-vault"
test -x "$BIN_A" && test -x "$BIN_B"
check_release_binary "$BIN_A"
if command -v shasum >/dev/null; then
  HA=$(shasum -a 256 "$BIN_A" | awk '{print $1}')
  HB=$(shasum -a 256 "$BIN_B" | awk '{print $1}')
else
  HA=$(sha256sum "$BIN_A" | awk '{print $1}')
  HB=$(sha256sum "$BIN_B" | awk '{print $1}')
fi
python3 - "$OUT" "$HA" "$HB" <<'PY'
import json,sys
out,ha,hb=sys.argv[1:4]
identical = ha == hb
import os
# Default hard-fail on non-identity. Opt out with DUAL_BUILD_REQUIRE_IDENTICAL=0.
require = os.environ.get("DUAL_BUILD_REQUIRE_IDENTICAL","1") not in ("0","false","no")
passed = identical if require else True
report={
  "kind":"dual_build_compare",
  "sha256_a": ha,
  "sha256_b": hb,
  "byte_identical": identical,
  "source_date_epoch": 1700000000,
  "require_identical": require,
  "passed": passed,
  "note": "Hard-fails unless DUAL_BUILD_REQUIRE_IDENTICAL=0. Use SOURCE_DATE_EPOCH and separate target dirs.",
}
json.dump(report, open(out,"w"), indent=2)
print(json.dumps(report, indent=2))
sys.exit(0 if passed else 1)
PY
