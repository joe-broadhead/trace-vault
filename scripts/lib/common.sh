#!/usr/bin/env bash
# Shared helper for trace-vault operational scripts (Blood 0.0.25 port).
ensure_bin() {
  BIN="${TRACE_VAULT_BIN:-$ROOT/tv/trace-vault}"
  if [[ ! -x "$BIN" ]]; then
    blood build --release --opt z --lto full --strip-blame tv.main -o "$ROOT/tv/trace-vault" >/dev/null
    BIN="$ROOT/tv/trace-vault"
  fi
  export BIN
}
