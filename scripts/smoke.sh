#!/usr/bin/env bash
# CLI end-to-end smoke over the repository fixtures, in a fresh temporary
# vault. CI, `make smoke` and `just smoke` all run this.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

TMP_ROOT="${TMPDIR:-/tmp}"
WORKDIR="$(mktemp -d "${TMP_ROOT%/}/tv-smoke.XXXXXX")"
trap 'rm -rf "$WORKDIR"' EXIT
VAULT="$WORKDIR/vault"
tv() { cargo run --locked -q -p tv-cli -- "$@"; }

cargo build --locked -p tv-cli
tv --vault "$VAULT" init
tv --vault "$VAULT" status
tv --vault "$VAULT" ingest --root fixtures
tv --vault "$VAULT" verify
tv conformance
tv --vault "$VAULT" support-bundle --out "$WORKDIR/support"
tv --vault "$VAULT" rebuild
echo "smoke ok"
