#!/usr/bin/env bash
# Clean-machine style smoke from a release archive (no Blood toolchain required for run).
set -euo pipefail
ARCHIVE="${1:?usage: clean-install-smoke.sh <archive.tar.gz> [fixtures-dir]}"
FIXTURES="${2:-}"
WORKDIR=$(mktemp -d /tmp/tv-clean.XXXXXX)
trap 'rm -rf "$WORKDIR"' EXIT
tar -xzf "$ARCHIVE" -C "$WORKDIR"
BIN=$(find "$WORKDIR" -type f -name trace-vault | head -1)
test -x "$BIN"
VAULT="$WORKDIR/vault"
"$BIN" --vault "$VAULT" init
"$BIN" --vault "$VAULT" status
# Run conformance whenever fixtures are supplied or present (never swallow failures).
if [[ -n "$FIXTURES" ]]; then
  "$BIN" conformance "$FIXTURES" >/dev/null
elif [[ -d "$WORKDIR/fixtures/providers" ]]; then
  "$BIN" conformance "$WORKDIR/fixtures/providers" >/dev/null
elif [[ -d "fixtures/providers" ]]; then
  "$BIN" conformance fixtures/providers >/dev/null
else
  echo "note: fixtures/providers not present; skipping conformance check" >&2
fi
echo "clean-install-smoke ok: $BIN"
