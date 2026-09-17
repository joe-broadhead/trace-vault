#!/usr/bin/env bash
# Fail if any third-party GitHub Action uses a mutable tag ref.
# Allowed: full 40-char commit SHAs. Local actions (./) are OK.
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

if [[ "${fail}" -ne 0 ]]; then
  echo "All third-party Actions must be pinned to a full commit SHA."
  exit 1
fi
echo "Action pin check OK."
