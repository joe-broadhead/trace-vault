#!/usr/bin/env bash
# Build a release archive for this host: gates, release binary, smoke, fixture
# soak, SBOM, provenance and checksums. Every step is fatal.
#
# This script signs nothing. Release signing is keyless Sigstore cosign in
# .github/workflows/release.yml, so only CI can produce a signature.
# NEVER changes GitHub repository settings or visibility.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

"$ROOT/scripts/version_check.sh"
VERSION="$(tr -d '[:space:]' < VERSION)"
DIST="$ROOT/dist/trace-vault-${VERSION}"
TARGET_TRIPLE="${TARGET_TRIPLE:-$(rustc -vV | awk '/host:/{print $2}')}"
STAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
GIT_SHA="$(git rev-parse HEAD)"
GIT_DESC="$(git describe --always --dirty 2>/dev/null || echo "$GIT_SHA")"

echo "==> release-candidate ${VERSION} (${GIT_DESC}) for ${TARGET_TRIPLE}"
rm -rf "$DIST"
mkdir -p "$DIST/bin" "$DIST/docs/contracts" "$DIST/licenses" "$DIST/sbom" \
  "$DIST/share/completions"

echo "==> tests"
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check

echo "==> release build"
# Panic locations in dependencies embed the absolute path of the cargo
# registry (for example /Users/<name>/.cargo/registry/...). Map it to a
# neutral prefix so the shipped binary names no directory of the build host.
CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${CARGO_HOME_DIR}=/cargo" \
  cargo build --locked --release -p tv-cli
BIN="$ROOT/target/release/trace-vault"
test -x "$BIN"
if LC_ALL=C grep -a -q -F -e "$HOME/" -e "$ROOT/" -e TRACE_VAULT_INJECT "$BIN"; then
  echo "release binary embeds a build-host path or a test hook" >&2
  exit 1
fi
cp "$BIN" "$DIST/bin/trace-vault"
# An explicit file list: nothing under docs/ ships unless it is named here.
# scripts/clean-install-smoke.sh fails on any file outside this set.
cp README.md CHANGELOG.md SECURITY.md SUPPORT.md "$DIST/docs/"
cp docs/contracts/context-pack.v1.schema.json "$DIST/docs/contracts/"
cp LICENSE-APACHE LICENSE-MIT "$DIST/licenses/"
"$ROOT/scripts/generate-third-party-notices.sh" "$DIST/licenses/THIRD_PARTY_NOTICES.md" \
  --target "$TARGET_TRIPLE" --with-texts
cp crates/tv-cli/completions/trace-vault.bash crates/tv-cli/completions/trace-vault.zsh \
  crates/tv-cli/completions/trace-vault.fish "$DIST/share/completions/"

echo "==> smoke"
SMOKE="$(mktemp -d)"
"$DIST/bin/trace-vault" --vault "$SMOKE" init
"$DIST/bin/trace-vault" --vault "$SMOKE" ingest --root fixtures/providers >/dev/null
"$DIST/bin/trace-vault" --vault "$SMOKE" verify
"$DIST/bin/trace-vault" conformance >/dev/null
rm -rf "$SMOKE"

echo "==> accelerated soak (fixture)"
# The report stays beside the archive, not inside it.
SOAK_CYCLES="${SOAK_CYCLES:-15}" TRACE_VAULT_BIN="$DIST/bin/trace-vault" \
  SOAK_REPORT="$ROOT/dist/soak-report-${TARGET_TRIPLE}.json" \
  "$ROOT/scripts/soak.sh"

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
  "binary": "bin/trace-vault"
}
JSON

echo "==> checksums"
(
  cd "$DIST"
  if command -v shasum >/dev/null; then
    find . -type f ! -name 'SHA256SUMS' -print0 | sort -z | xargs -0 shasum -a 256 > SHA256SUMS
  else
    find . -type f ! -name 'SHA256SUMS' -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
  fi
)

ARCHIVE="$ROOT/dist/trace-vault-${VERSION}-${TARGET_TRIPLE}.tar.gz"
# COPYFILE_DISABLE stops macOS tar adding ._* extended-attribute files.
COPYFILE_DISABLE=1 tar -C "$ROOT/dist" -czf "$ARCHIVE" "trace-vault-${VERSION}"
(
  cd "$ROOT/dist"
  if command -v shasum >/dev/null; then
    shasum -a 256 "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256"
  else
    sha256sum "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256"
  fi
)

echo "==> done (unsigned; the release workflow signs with cosign)"
echo "artifacts: $DIST"
echo "archive:   $ARCHIVE"
cat "$ARCHIVE.sha256"
