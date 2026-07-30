#!/usr/bin/env bash
# Detached OpenSSL signatures for private RC artifacts.
# Does NOT publish anything or change repository visibility.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="${1:-$ROOT/dist}"
KEY_DIR="${TV_SIGNING_KEY_DIR:-$ROOT/.signing}"
KEY="$KEY_DIR/rc-signing.pem"
PUB="$KEY_DIR/rc-signing.pub.pem"

mkdir -p "$KEY_DIR"
if [[ ! -f "$KEY" ]]; then
  echo "==> generating local RSA signing key (private RC; do not commit)"
  openssl genrsa -out "$KEY" 4096 2>/dev/null
  openssl rsa -in "$KEY" -pubout -out "$PUB" 2>/dev/null
  chmod 600 "$KEY"
  echo "wrote $KEY and $PUB"
fi

shopt -s nullglob
files=("$DIST"/*.tar.gz "$DIST"/**/SHA256SUMS "$DIST"/**/PROVENANCE.json)
# also top-level sha256 sidecars
for f in "$DIST"/*.tar.gz "$DIST"/*.sha256; do
  [[ -f "$f" ]] || continue
  sig="${f}.sig"
  openssl dgst -sha256 -sign "$KEY" -out "$sig" "$f"
  openssl dgst -sha256 -verify "$PUB" -signature "$sig" "$f" >/dev/null
  echo "signed $(basename "$f") -> $(basename "$sig")"
done

# Sign SHA256SUMS inside versioned dirs
for sums in "$DIST"/trace-vault-*/SHA256SUMS; do
  [[ -f "$sums" ]] || continue
  openssl dgst -sha256 -sign "$KEY" -out "${sums}.sig" "$sums"
  openssl dgst -sha256 -verify "$PUB" -signature "${sums}.sig" "$sums" >/dev/null
  echo "signed $(basename "$(dirname "$sums")")/SHA256SUMS"
done

echo "==> public key for distribution: $PUB"
echo "verify example: openssl dgst -sha256 -verify $PUB -signature FILE.sig FILE"
