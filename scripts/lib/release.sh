#!/usr/bin/env bash
# The release build's path remapping and the check that the binary names no
# build-host directory. Sourced (not executed) by release-candidate.sh, which
# the release workflow runs, and by dual-build-compare.sh, so every release
# build uses these flags. Expects the caller to have set ROOT.

# Export flags that map every build-host directory a release binary can embed
# to a neutral prefix:
#   - the cargo home (registry sources: dependency panic locations) -> /cargo
#   - the checkout (absolute workspace or OUT_DIR paths) -> .
#   - the rustup home, when set -> /rustup
#   - the toolchain sysroot -> /rustc-sysroot, and its rust-src -> /rustc/<commit>,
#     the path std's own panic locations already use. With rust-src installed,
#     rustc writes std's real source path into generic code it inlines.
# rustc reads them from CARGO_ENCODED_RUSTFLAGS (any existing RUSTFLAGS are
# kept), which keeps a path with spaces whole. C code that build scripts
# compile (SQLite, zstd) gets the same maps through -ffile-prefix-map, which
# covers __FILE__ and debug info and which rustc's remap does not reach.
release_build_env() {
  local cargo_home="${CARGO_HOME:-$HOME/.cargo}"
  local sysroot commit
  sysroot="$(rustc --print sysroot)"
  commit="$(rustc -vV | awk '/^commit-hash:/{print $2}')"
  # rustc applies the last matching map, so the most specific comes last.
  local maps=()
  [[ -n "${RUSTUP_HOME:-}" ]] && maps+=("$RUSTUP_HOME=/rustup")
  maps+=("$sysroot=/rustc-sysroot")
  if [[ -n "$commit" && "$commit" != unknown ]]; then
    maps+=("$sysroot/lib/rustlib/src/rust=/rustc/$commit")
  fi
  maps+=("$cargo_home=/cargo" "$ROOT=.")

  local rustflags=() cflags="" map
  if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
    IFS=$'\x1f' read -r -a rustflags <<<"$CARGO_ENCODED_RUSTFLAGS"
  elif [[ -n "${RUSTFLAGS:-}" ]]; then
    read -r -a rustflags <<<"$RUSTFLAGS"
  fi
  for map in "${maps[@]}"; do
    rustflags+=("--remap-path-prefix=$map")
  done
  for map in "$cargo_home=/cargo" "$ROOT=."; do
    cflags+=" $(printf '%q' "-ffile-prefix-map=$map")"
  done
  CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; printf '%s' "${rustflags[*]}")"
  export CARGO_ENCODED_RUSTFLAGS
  unset RUSTFLAGS
  # The cc crate splits *FLAGS on spaces unless told they are shell-quoted.
  export CC_SHELL_ESCAPED_FLAGS=1
  export CFLAGS="${CFLAGS:-}${cflags}"
  export CXXFLAGS="${CXXFLAGS:-}${cflags}"
}

# Fail when the binary embeds the build host's home or checkout path, or a
# TRACE_VAULT_INJECT test hook, and print what matched (deduplicated, at most
# 20 strings, the home shown as ~) so a CI log names the source.
check_release_binary() {
  local bin="$1"
  if ! LC_ALL=C grep -a -q -F -e "$HOME/" -e "$ROOT/" -e TRACE_VAULT_INJECT "$bin"; then
    return 0
  fi
  echo "release binary embeds a build-host path or a test hook:" >&2
  python3 - "$bin" "$HOME" "$ROOT" <<'PY' >&2 || true
import re, sys
path, home, root = sys.argv[1:4]
data = open(path, "rb").read()
needles = [n.encode() for n in (home + "/", root + "/", "TRACE_VAULT_INJECT")]
printable = re.compile(rb"[\x20-\x7e]")
found = []
for needle in needles:
    for m in re.finditer(re.escape(needle), data):
        start, end = m.start(), m.end()
        while start > 0 and m.start() - start < 200 and printable.match(data, start - 1):
            start -= 1
        while end < len(data) and end - m.end() < 200 and printable.match(data, end):
            end += 1
        text = data[start:end].decode("ascii", "replace").replace(home + "/", "~/")
        if text not in found:
            found.append(text)
for text in found[:20]:
    print("  " + text)
if len(found) > 20:
    print(f"  ... and {len(found) - 20} more")
PY
  return 1
}
