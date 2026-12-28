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

# Create a Blood bundle backup (<dest>/{manifest.json,vault.sqlite3,blobs/})
# under a parent directory and print the resulting bundle directory path.
backup_path() {
  local vault="$1"
  local bak_parent="$2"
  mkdir -p "$bak_parent"
  local ts suffix dest
  ts=$(date -u +%Y%m%dT%H%M%SZ)
  suffix=$(python3 -c 'import uuid; print(uuid.uuid4().hex[:12])')
  dest="${bak_parent%/}/bundle-${ts}-${suffix}"
  "$BIN" --json --vault "$vault" backup --out "$dest" >/dev/null
  test -f "$dest/manifest.json"
  test -f "$dest/vault.sqlite3"
  test -d "$dest/blobs"
  printf '%s\n' "$dest"
}
