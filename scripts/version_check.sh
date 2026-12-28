#!/usr/bin/env bash
# Ensure VERSION, tv/package.blood, and tv/domain.blood TV_VERSION agree.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ver="$(tr -d ' \t\r\n' < VERSION)"
pkg_ver="$(sed -n 's/^[[:space:]]*version:[[:space:]]*"\([^"]*\)".*/\1/p' tv/package.blood | head -n1)"
dom_ver="$(sed -n 's/^pub const TV_VERSION: str = "\([^"]*\)".*/\1/p' tv/domain.blood | head -n1)"

fail=0
if [[ "${pkg_ver}" != "${ver}" ]]; then
  echo "tv/package.blood version (${pkg_ver}) != VERSION (${ver})"
  fail=1
fi
if [[ "${dom_ver}" != "${ver}" ]]; then
  echo "tv/domain.blood TV_VERSION (${dom_ver}) != VERSION (${ver})"
  fail=1
fi
if [[ "${fail}" -ne 0 ]]; then
  exit 1
fi
echo "Version check OK (${ver})."
