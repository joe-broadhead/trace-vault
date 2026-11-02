#!/usr/bin/env bash
# Self-test for the release tooling: version_check.sh, release-notes.sh, the
# archive file list in clean-install-smoke.sh and the release binary's path
# check in lib/release.sh. Each case runs the real script against a throwaway
# skeleton repository or file, so nothing here reads or changes this checkout.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP_ROOT="${TMPDIR:-/tmp}"
WORKDIR="$(mktemp -d "${TMP_ROOT%/}/tv-tooling.XXXXXX")"
trap 'rm -rf "$WORKDIR"' EXIT

failures=0
pass() { echo "  ok   $1"; }
fail() { echo "  FAIL $1" >&2; failures=$((failures + 1)); }

# expect <0|1> <name> <cmd...>: 0 = must succeed, 1 = must fail.
expect() {
  local want="$1" name="$2"
  shift 2
  if "$@" >"$WORKDIR/out" 2>&1; then
    [[ "$want" == 0 ]] && pass "$name" || { fail "$name (succeeded, expected failure)"; cat "$WORKDIR/out" >&2; }
  else
    [[ "$want" == 1 ]] && pass "$name" || { fail "$name (failed, expected success)"; cat "$WORKDIR/out" >&2; }
  fi
}

# skeleton <dir> <VERSION> <Cargo.toml version> <Cargo.lock crate version> <CHANGELOG version>
skeleton() {
  local dir="$1"
  rm -rf "$dir"
  mkdir -p "$dir/scripts" "$dir/crates/tv-demo"
  cp "$ROOT/scripts/version_check.sh" "$ROOT/scripts/release-notes.sh" "$dir/scripts/"
  printf '%s\n' "$2" > "$dir/VERSION"
  printf '[workspace]\nmembers = ["crates/tv-demo"]\n\n[workspace.package]\nversion = "%s"\n' "$3" > "$dir/Cargo.toml"
  printf '[package]\nname = "tv-demo"\nversion.workspace = true\n' > "$dir/crates/tv-demo/Cargo.toml"
  cat > "$dir/Cargo.lock" <<EOF
version = 4

[[package]]
name = "serde"
version = "9.9.9"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "tv-demo"
version = "$4"
EOF
  cat > "$dir/CHANGELOG.md" <<EOF
# Changelog

## [Unreleased]

## [$5] — 2026-01-02

### Fixed
- The newest entry.

## [0.0.1] — 2026-01-01

### Added
- An older entry.
EOF
}

repo="$WORKDIR/repo"
check() { (cd "$repo" && ./scripts/version_check.sh "$@"); }

echo "version_check.sh"
for v in 1.0.0 0.9.0 1.0.0-alpha.1 1.0.0-beta.1 1.0.0-rc.12; do
  skeleton "$repo" "$v" "$v" "$v" "$v"
  expect 0 "accepts $v" check
done
for v in 1.0 1.0.0-beta 1.0.0-preview.1 1.0.0-beta.01 01.0.0 v1.0.0 1.0.0+build.1; do
  skeleton "$repo" "$v" "$v" "$v" "$v"
  expect 1 "rejects $v" check
done
skeleton "$repo" 1.0.0-beta.2 1.0.0 1.0.0-beta.2 1.0.0-beta.2
expect 1 "rejects Cargo.toml != VERSION" check
skeleton "$repo" 1.0.0-beta.2 1.0.0-beta.2 1.0.0 1.0.0-beta.2
expect 1 "rejects a stale Cargo.lock" check
skeleton "$repo" 1.0.0-beta.2 1.0.0-beta.2 1.0.0-beta.2 1.0.0
expect 0 "accepts a VERSION in progress while its entries are under [Unreleased]" check
expect 1 "rejects a tag whose VERSION has no CHANGELOG section" check --tag v1.0.0-beta.2
perl -ni -e 'print unless /^## \[Unreleased\]/' "$repo/CHANGELOG.md"
expect 1 "rejects a VERSION with neither its own nor an [Unreleased] section" check
skeleton "$repo" 1.0.0-beta.2 1.0.0-beta.2 1.0.0-beta.2 1.0.0-beta.2
expect 0 "accepts the matching tag" check --tag v1.0.0-beta.2
expect 1 "rejects a tag without the pre-release (binary would report another version)" check --tag v1.0.0
expect 1 "rejects a tag without the v prefix" check --tag 1.0.0-beta.2
skeleton "$repo" 1.0.0 1.0.0 1.0.0 1.0.0
expect 1 "rejects a pre-release tag on a release VERSION" check --tag v1.0.0-beta.1

echo "release-notes.sh"
skeleton "$repo" 1.0.0-beta.2 1.0.0-beta.2 1.0.0-beta.2 1.0.0-beta.2
notes() { (cd "$repo" && ./scripts/release-notes.sh "$@"); }
expect 0 "prints an existing section" notes 1.0.0-beta.2
if grep -q 'The newest entry' "$WORKDIR/out" && ! grep -q 'An older entry' "$WORKDIR/out" \
  && grep -q 'workflows/release.yml@refs/tags/v1.0.0-beta.2' "$WORKDIR/out"; then
  pass "section stops at the next heading and names the tag's signing identity"
else
  fail "section stops at the next heading and names the tag's signing identity"
  cat "$WORKDIR/out" >&2
fi
expect 0 "accepts a leading v" notes v1.0.0-beta.2
expect 1 "fails for a missing section" notes 9.9.9
expect 1 "fails for an empty section" notes Unreleased

echo "clean-install-smoke.sh archive contents"
stage() {
  local top="$WORKDIR/stage/trace-vault-0.0.0"
  rm -rf "$WORKDIR/stage"
  mkdir -p "$top/bin" "$top/docs/contracts" "$top/licenses" "$top/sbom" "$top/share/completions"
  printf '#!/bin/sh\nexit 0\n' > "$top/bin/trace-vault"
  chmod +x "$top/bin/trace-vault"
  for f in docs/CHANGELOG.md docs/README.md docs/SECURITY.md docs/SUPPORT.md \
    docs/contracts/context-pack.v1.schema.json licenses/LICENSE-APACHE licenses/LICENSE-MIT \
    licenses/THIRD_PARTY_NOTICES.md sbom/sbom.spdx.json PROVENANCE.json \
    share/completions/trace-vault.bash share/completions/trace-vault.fish share/completions/trace-vault.zsh; do
    echo "$f" > "$top/$f"
  done
}
seal() {
  local top="$WORKDIR/stage/trace-vault-0.0.0"
  (cd "$top" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 shasum -a 256 > SHA256SUMS)
  COPYFILE_DISABLE=1 tar -C "$WORKDIR/stage" -czf "$WORKDIR/archive.tar.gz" trace-vault-0.0.0
}
smoke() { "$ROOT/scripts/clean-install-smoke.sh" "$WORKDIR/archive.tar.gz"; }
stage && seal
expect 0 "accepts exactly the release file list" smoke
stage && mkdir -p "$WORKDIR/stage/trace-vault-0.0.0/docs/release" \
  && echo internal > "$WORKDIR/stage/trace-vault-0.0.0/docs/release/STATUS.md" && seal
expect 1 "rejects an archive carrying docs/release/" smoke
stage && rm "$WORKDIR/stage/trace-vault-0.0.0/licenses/LICENSE-APACHE" && seal
expect 1 "rejects an archive missing a licence" smoke
stage && seal && echo tampered >> "$WORKDIR/stage/trace-vault-0.0.0/docs/README.md" \
  && COPYFILE_DISABLE=1 tar -C "$WORKDIR/stage" -czf "$WORKDIR/archive.tar.gz" trace-vault-0.0.0
expect 1 "rejects a file that does not match SHA256SUMS" smoke

echo "release build path check"
guard() {
  (
    HOME="$WORKDIR/home"
    ROOT="$WORKDIR/checkout"
    # shellcheck source=lib/release.sh
    source "$ROOT_LIB/release.sh"
    check_release_binary "$WORKDIR/bin"
  )
}
ROOT_LIB="$ROOT/scripts/lib"
printf 'core\0/rustc/0123/library/core/src/str/mod.rs\0/cargo/registry/src/x/lib.rs\0' > "$WORKDIR/bin"
expect 0 "accepts remapped paths" guard
for leak in "$WORKDIR/home/.rustup/toolchains/x/lib/rustlib/src/rust/library/core/src/str/mod.rs" \
  "$WORKDIR/checkout/target/release/build/x/out/gen.rs" "TRACE_VAULT_INJECT_COMMIT_FAIL"; do
  printf 'core\0%s\0tail' "$leak" > "$WORKDIR/bin"
  expect 1 "rejects ${leak#"$WORKDIR"/}" guard
done
printf '\1%s/.cargo/registry/src/a.rs\0%s/.cargo/registry/src/a.rs\0' "$WORKDIR/home" "$WORKDIR/home" \
  > "$WORKDIR/bin"
guard >/dev/null 2>"$WORKDIR/out" || true
if grep -qx '  ~/.cargo/registry/src/a.rs' "$WORKDIR/out" && [[ "$(grep -c registry "$WORKDIR/out")" == 1 ]] \
  && ! grep -q "$WORKDIR/home" "$WORKDIR/out"; then
  pass "names each match once, with the home as ~"
else
  fail "names each match once, with the home as ~"
  cat "$WORKDIR/out" >&2
fi
for i in $(seq 1 25); do printf '%s/leak-%02d\0' "$WORKDIR/home" "$i"; done > "$WORKDIR/bin"
guard >/dev/null 2>"$WORKDIR/out" || true
if [[ "$(grep -c '~/leak-' "$WORKDIR/out")" == 20 ]] && grep -q '\.\.\. and 5 more' "$WORKDIR/out"; then
  pass "caps the list at 20 strings"
else
  fail "caps the list at 20 strings"
  cat "$WORKDIR/out" >&2
fi

if [[ "$failures" -ne 0 ]]; then
  echo "release tooling self-test: ${failures} failure(s)" >&2
  exit 1
fi
echo "release tooling self-test ok"
