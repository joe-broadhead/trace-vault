#!/usr/bin/env bash
# Print the GitHub release body for a version: its CHANGELOG.md section plus
# how to verify the signed artifacts. The release workflow uses this, so the
# CHANGELOG is the only place release notes are written.
#
# Usage: release-notes.sh <version>   (e.g. 1.2.3 or 1.2.3-beta.1, no leading v)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

version="${1:?usage: release-notes.sh <version>}"
version="${version#v}"
repo="${GITHUB_REPOSITORY:-joe-broadhead/trace-vault}"

section="$(awk -v want="## [${version}]" '
  index($0, "## [") == 1 { if (found) exit; if (index($0, want) == 1) { found = 1; next } }
  found { print }
' CHANGELOG.md)"
if [ -z "$(printf '%s' "${section}" | tr -d '[:space:]')" ]; then
  echo "CHANGELOG.md has no ## [${version}] section, or it is empty" >&2
  exit 1
fi

printf '%s\n' "${section}"
cat <<EOF

### Verifying the artifacts

Every archive is listed in \`SHA256SUMS\`, which is signed with Sigstore
cosign (keyless, from this repository's release workflow):

\`\`\`sh
cosign verify-blob \\
  --bundle SHA256SUMS.bundle \\
  --certificate-identity "https://github.com/${repo}/.github/workflows/release.yml@refs/tags/v${version}" \\
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \\
  SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS   # macOS: shasum -a 256 --ignore-missing -c SHA256SUMS
\`\`\`
EOF
