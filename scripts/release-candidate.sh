#!/usr/bin/env bash
# Build a private release-candidate artifact set.
# NEVER changes GitHub repository visibility.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version = ' Cargo.toml | sed 's/.*"\(.*\)"/\1/')"
DIST="$ROOT/dist/trace-vault-${VERSION}"
TARGET_TRIPLE="${TARGET_TRIPLE:-$(rustc -vV | awk '/host:/{print $2}')}"
STAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
GIT_SHA="$(git rev-parse HEAD)"
GIT_DESC="$(git describe --always --dirty 2>/dev/null || echo "$GIT_SHA")"

echo "==> release-candidate ${VERSION} (${GIT_DESC}) for ${TARGET_TRIPLE}"
rm -rf "$DIST"
mkdir -p "$DIST/bin" "$DIST/docs" "$DIST/licenses" "$DIST/sbom" \
  "$DIST/share/completions" "$DIST/share/man"

echo "==> tests"
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check

echo "==> release build"
cargo build --locked --release -p tv-cli
BIN="$ROOT/target/release/trace-vault"
test -x "$BIN"
cp "$BIN" "$DIST/bin/trace-vault"
cp README.md CHANGELOG.md LICENSE-APACHE LICENSE-MIT SUPPORT.md GOVERNANCE.md \
  CODE_OF_CONDUCT.md CONTRIBUTING.md THIRD_PARTY_NOTICES.md SECURITY.md \
  "$DIST/docs/" 2>/dev/null || true
cp LICENSE-APACHE LICENSE-MIT "$DIST/licenses/"
if [[ -x "$ROOT/scripts/generate-third-party-notices.sh" ]]; then
  "$ROOT/scripts/generate-third-party-notices.sh" "$DIST/licenses/THIRD_PARTY_NOTICES.md" || true
fi
cp -R docs/security docs/providers docs/runbooks docs/release docs/adr docs/architecture \
  docs/concepts docs/user docs/VISION.md docs/GLOSSARY.md \
  "$DIST/docs/" 2>/dev/null || true
cp "$ROOT"/crates/tv-cli/completions/* "$DIST/share/completions/" 2>/dev/null || true
cp "$ROOT/docs/man/trace-vault.1.md" "$DIST/share/man/" 2>/dev/null || true

echo "==> smoke"
SMOKE="$(mktemp -d)"
"$DIST/bin/trace-vault" --vault "$SMOKE" init
"$DIST/bin/trace-vault" --vault "$SMOKE" ingest --root fixtures/providers >/dev/null
"$DIST/bin/trace-vault" --vault "$SMOKE" verify
"$DIST/bin/trace-vault" conformance >/dev/null
rm -rf "$SMOKE"

echo "==> accelerated soak (fixture)"
SOAK_CYCLES="${SOAK_CYCLES:-15}" TRACE_VAULT_BIN="$DIST/bin/trace-vault" \
  SOAK_REPORT="$DIST/docs/soak-report.json" \
  "$ROOT/scripts/soak.sh" || echo "warn: soak non-fatal for RC packaging"

echo "==> SBOM (cargo-metadata SPDX-lite JSON)"
python3 "$ROOT/scripts/generate-sbom.py" > "$DIST/sbom/sbom.spdx.json"

echo "==> provenance"
cat > "$DIST/PROVENANCE.json" <<JSON
{
  "name": "trace-vault",
  "version": "${VERSION}",
  "git_sha": "${GIT_SHA}",
  "git_describe": "${GIT_DESC}",
  "built_at_utc": "${STAMP}",
  "target_triple": "${TARGET_TRIPLE}",
  "rustc": "$(rustc -vV | tr '\n' ' ')",
  "cargo": "$(cargo -V)",
  "visibility_note": "Private RC artifact. Repository visibility must not be changed by this script.",
  "binary": "bin/trace-vault",
  "signature": "openssl-sha256-detached (.sig beside artifacts)"
}
JSON

echo "==> checksums"
(
  cd "$DIST"
  if command -v shasum >/dev/null; then
    find . -type f ! -name 'SHA256SUMS' ! -name '*.sig' -print0 | sort -z | xargs -0 shasum -a 256 > SHA256SUMS
  else
    find . -type f ! -name 'SHA256SUMS' ! -name '*.sig' -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
  fi
)

ARCHIVE="$ROOT/dist/trace-vault-${VERSION}-${TARGET_TRIPLE}.tar.gz"
tar -C "$ROOT/dist" -czf "$ARCHIVE" "trace-vault-${VERSION}"
(
  cd "$ROOT/dist"
  if command -v shasum >/dev/null; then
    shasum -a 256 "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256"
  else
    sha256sum "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256"
  fi
)

echo "==> sign (openssl detached; private RC; keys in .signing/ gitignored)"
chmod +x "$ROOT/scripts/sign-release.sh" "$ROOT/scripts/soak.sh" \
  "$ROOT/scripts/dogfood-qualify.sh" "$ROOT/scripts/clean-install-smoke.sh" 2>/dev/null || true
"$ROOT/scripts/sign-release.sh" "$ROOT/dist" || echo "warn: signing skipped/failed"

echo "==> done"
echo "artifacts: $DIST"
echo "archive:   $ARCHIVE"
cat "$ARCHIVE.sha256"
