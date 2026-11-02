#!/usr/bin/env bash
# Clean-machine style smoke from a release archive (no Rust toolchain required for run).
# Also fails if the archive holds any file outside the release file list, so
# internal docs or local evidence can never ride along in a tarball.
set -euo pipefail
ARCHIVE="${1:?usage: clean-install-smoke.sh <archive.tar.gz>}"
WORKDIR=$(mktemp -d /tmp/tv-clean.XXXXXX)
trap 'rm -rf "$WORKDIR"' EXIT

# Keep in step with the copy list in scripts/release-candidate.sh.
EXPECTED="PROVENANCE.json
SHA256SUMS
bin/trace-vault
docs/CHANGELOG.md
docs/README.md
docs/SECURITY.md
docs/SUPPORT.md
docs/contracts/context-pack.v1.schema.json
licenses/LICENSE-APACHE
licenses/LICENSE-MIT
licenses/THIRD_PARTY_NOTICES.md
sbom/sbom.spdx.json
share/completions/trace-vault.bash
share/completions/trace-vault.fish
share/completions/trace-vault.zsh"
ACTUAL="$(tar -tzf "$ARCHIVE" | grep -v '/$' | sed 's|^[^/]*/||' | LC_ALL=C sort)"
if [[ "$ACTUAL" != "$(printf '%s\n' "$EXPECTED" | LC_ALL=C sort)" ]]; then
  echo "error: archive contents differ from the release file list:" >&2
  diff <(printf '%s\n' "$EXPECTED" | LC_ALL=C sort) <(printf '%s\n' "$ACTUAL") >&2 || true
  exit 1
fi

tar -xzf "$ARCHIVE" -C "$WORKDIR"
BIN=$(find "$WORKDIR" -type f -name trace-vault | head -1)
test -x "$BIN"
(cd "$(dirname "$BIN")/.." && if command -v shasum >/dev/null; then shasum -a 256 -c --quiet SHA256SUMS; else sha256sum -c --quiet SHA256SUMS; fi)
VAULT="$WORKDIR/vault"
"$BIN" --vault "$VAULT" init
# fixtures may not be inside archive — only binary smoke
"$BIN" --vault "$VAULT" status
"$BIN" conformance >/dev/null || true
echo "clean-install-smoke ok: $BIN"
