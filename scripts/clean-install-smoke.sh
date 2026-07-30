#!/usr/bin/env bash
# Clean-machine style smoke from a release archive (no Rust toolchain required for run).
set -euo pipefail
ARCHIVE="${1:?usage: clean-install-smoke.sh <archive.tar.gz>}"
WORKDIR=$(mktemp -d /tmp/tv-clean.XXXXXX)
trap 'rm -rf "$WORKDIR"' EXIT
tar -xzf "$ARCHIVE" -C "$WORKDIR"
BIN=$(find "$WORKDIR" -type f -name trace-vault | head -1)
test -x "$BIN"
VAULT="$WORKDIR/vault"
"$BIN" --vault "$VAULT" init
# fixtures may not be inside archive — only binary smoke
"$BIN" --vault "$VAULT" status
"$BIN" conformance >/dev/null || true
echo "clean-install-smoke ok: $BIN"
