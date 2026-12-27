#!/usr/bin/env bash
# Fail if any third-party GitHub Action uses a mutable tag ref,
# OR if any workflow run: step pipes curl/wget directly into sh/bash.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

fail=0
while IFS= read -r line; do
  ref="$(echo "$line" | sed -n 's/.*uses:[[:space:]]*\([^[:space:]#]*\).*/\1/p')"
  [[ -z "${ref}" ]] && continue
  if [[ "${ref}" == ./* ]]; then
    continue
  fi
  pin="${ref##*@}"
  if [[ "${pin}" =~ ^[0-9a-f]{40}$ ]]; then
    continue
  fi
  echo "UNPINNED ACTION: ${line}"
  fail=1
done < <(grep -REn --include='*.yml' --include='*.yaml' '^\s*uses:' .github/workflows || true)

if grep -REn --include='*.yml' --include='*.yaml' '(curl|wget)[^|]*\|[[:space:]]*(sh|bash)' .github/workflows; then
  echo "UNVERIFIED REMOTE PIPE-TO-SHELL FOUND IN WORKFLOW."
  fail=1
fi

if [[ "${fail}" -ne 0 ]]; then
  echo "All third-party Actions must be pinned to a full commit SHA and remote scripts must be checksum-verified."
  exit 1
fi
echo "Action pin and supply-chain check OK."
