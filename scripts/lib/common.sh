#!/usr/bin/env bash
# Shared helpers for scripts/ that need the trace-vault release binary.
# Sourced (not executed): expects the caller to have set ROOT and cd'd into it.

# Resolve the trace-vault release binary, building it when needed.
# Honors TRACE_VAULT_BIN (an existing executable path); otherwise resolves
# target/release/trace-vault and builds it if missing. Sets the global BIN.
ensure_bin() {
  BIN="${TRACE_VAULT_BIN:-$ROOT/target/release/trace-vault}"
  if [[ ! -x "$BIN" ]]; then
    cargo build --locked --release -p tv-cli >/dev/null
    BIN="$ROOT/target/release/trace-vault"
  fi
}

# Run `backup --json` for a vault and print the resulting backup file path.
# Usage: backup_path <vault-dir> <out-dir>
backup_path() {
  "$BIN" --json --vault "$1" backup --out "$2" \
    | python3 -c "import json,sys; print(json.load(sys.stdin)['path'])"
}
