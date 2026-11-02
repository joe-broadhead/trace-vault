#!/usr/bin/env bash
# Ensure VERSION, the workspace Cargo.toml, every crate manifest, Cargo.lock,
# CHANGELOG and (optionally) a release tag agree. Without --tag, VERSION may be
# a version still in progress whose entries are under ## [Unreleased].
#
# Usage: version_check.sh [--tag vX.Y.Z[-alpha|beta|rc.N]]
#
# VERSION is SemVer: X.Y.Z for a release, X.Y.Z-alpha.N / -beta.N / -rc.N for a
# pre-release. A tag must be exactly "v" + VERSION, so `trace-vault --version`,
# the archive names and the tag always name the same version.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

tag=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag)
      tag="${2:?--tag needs a value, e.g. --tag v1.2.3-beta.1}"
      shift 2
      ;;
    *)
      echo "usage: version_check.sh [--tag vX.Y.Z[-alpha|beta|rc.N]]" >&2
      exit 64
      ;;
  esac
done

version="$(tr -d '[:space:]' < VERSION)"
if ! [[ "${version}" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(alpha|beta|rc)\.(0|[1-9][0-9]*))?$ ]]; then
  echo "VERSION must be X.Y.Z or X.Y.Z-alpha.N, -beta.N or -rc.N (got: ${version})"
  exit 1
fi

ws_version="$(awk -F'"' '/^version = "/ { print $2; exit }' Cargo.toml)"
if [ "${ws_version}" != "${version}" ]; then
  echo "Cargo.toml workspace version (${ws_version}) != VERSION (${version})"
  exit 1
fi

fail=0
while IFS= read -r manifest; do
  if grep -q '^version\.workspace = true' "${manifest}"; then
    continue
  fi
  crate_version="$(awk -F'"' '/^version = "/ { print $2; exit }' "${manifest}")"
  if [ -n "${crate_version}" ] && [ "${crate_version}" != "${version}" ]; then
    echo "${manifest} version (${crate_version}) != VERSION (${version})"
    fail=1
  fi
done < <(find crates -maxdepth 2 -name Cargo.toml | sort)
[ "${fail}" -eq 0 ] || exit 1

# Workspace crates are the Cargo.lock packages without a `source` line.
lock_mismatch="$(awk -v want="${version}" '
  /^\[\[package\]\]/ { if (name != "" && src == 0 && ver != want) print name " " ver; name = ""; ver = ""; src = 0; next }
  /^name = "/ { split($0, a, "\""); name = a[2] }
  /^version = "/ { split($0, a, "\""); ver = a[2] }
  /^source = "/ { src = 1 }
  END { if (name != "" && src == 0 && ver != want) print name " " ver }
' Cargo.lock)"
if [ -n "${lock_mismatch}" ]; then
  echo "Cargo.lock workspace crates are not at ${version} (run \`cargo update --workspace\`):"
  echo "${lock_mismatch}"
  exit 1
fi

# A tagged release needs its own section. Between releases the changes sit
# under [Unreleased] until the maintainer names the version.
if [ -n "${tag}" ]; then
  if ! grep -qE "^## \[${version//./\\.}\]" CHANGELOG.md; then
    echo "CHANGELOG.md missing ## [${version}] entry (rename ## [Unreleased] before tagging)"
    exit 1
  fi
elif ! grep -qE "^## \[(${version//./\\.}|Unreleased)\]" CHANGELOG.md; then
  echo "CHANGELOG.md has neither a ## [${version}] nor a ## [Unreleased] section"
  exit 1
fi

if [ -n "${tag}" ] && [ "${tag}" != "v${version}" ]; then
  echo "tag ${tag} does not match VERSION ${version} (expected v${version})"
  exit 1
fi

echo "Version ${version} is consistent."
