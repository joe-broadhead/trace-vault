#!/usr/bin/env bash
# One private live-dogfood soak step (JOE-1428).
#
# Incremental ingest (+ periodic verify) against operator roots; appends a
# redacted metrics NDJSON line (counts/exit codes only — no session text).
#
# Usage:
#   export TRACE_VAULT_DIR=~/.trace-vault-dogfood
#   export TV_ROOTS="$HOME/.claude $HOME/.pi $HOME/.grok/memtrace $HOME/.local/share/opencode"
#   ./scripts/live-dogfood-step.sh
#
# Env:
#   TRACE_VAULT_BIN   binary (default: target/release/trace-vault)
#   TRACE_VAULT_DIR   vault directory (required)
#   TV_ROOTS          space-separated discovery roots (required)
#   TV_PROVIDERS      optional provider filter
#   TV_STATE_DIR      metrics dir (default: $TRACE_VAULT_DIR/soak-state)
#   TV_VERIFY_EVERY   verify every N steps (default: 10; 1 = every step)
#   TV_RUN_REBUILD    1 = rebuild after ingest (default: 0)
#   TV_TARGET_RUNS    goal counter for progress (default: 500)
#   TV_LOCK_RETRIES   vault lock retries for ingest (default: 6)
#   TV_LOCK_SLEEP_SEC sleep between lock retries (default: 10)
#   TV_STATUS_TIMEOUT_SEC cap status CLI (default: 90; 0 = skip status)
#
# Exit: 0 ok or soft-skip (lock contention), 2 verify warnings/incompleteness,
#       3 hard verify fail, 1 op fail
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VAULT="${TRACE_VAULT_DIR:-${TV_VAULT:-}}"
[[ -n "$VAULT" ]] || { echo "error: set TRACE_VAULT_DIR" >&2; exit 1; }
ROOTS_RAW="${TV_ROOTS:-}"
[[ -n "$ROOTS_RAW" ]] || { echo "error: set TV_ROOTS" >&2; exit 1; }

BIN="${TRACE_VAULT_BIN:-$ROOT/target/release/trace-vault}"
if [[ ! -x "$BIN" ]]; then
  cargo build --locked --release -p tv-cli
  BIN="$ROOT/target/release/trace-vault"
fi

STATE_DIR="${TV_STATE_DIR:-$VAULT/soak-state}"
mkdir -p "$STATE_DIR" "$VAULT"
METRICS="$STATE_DIR/metrics.ndjson"
COUNTER="$STATE_DIR/run_count"
LOCKFILE="$STATE_DIR/step.lock"
TARGET="${TV_TARGET_RUNS:-500}"
VERIFY_EVERY="${TV_VERIFY_EVERY:-10}"
RUN_REBUILD="${TV_RUN_REBUILD:-0}"
LOCK_RETRIES="${TV_LOCK_RETRIES:-6}"
LOCK_SLEEP="${TV_LOCK_SLEEP_SEC:-10}"
STATUS_TIMEOUT="${TV_STATUS_TIMEOUT_SEC:-90}"

# Run a command with optional wall-clock timeout (macOS-friendly; no GNU timeout required).
# Usage: run_with_timeout SECONDS outfile errfile -- cmd args...
# Sets global _run_rc. On timeout: kills process group, _run_rc=124.
_run_rc=0
run_with_timeout() {
  local secs="$1" out="$2" err="$3"
  shift 3
  if [[ "$1" == "--" ]]; then shift; fi
  if [[ "$secs" -le 0 ]]; then
    set +e
    "$@" >"$out" 2>"$err"
    _run_rc=$?
    set -e
    return 0
  fi
  set +e
  "$@" >"$out" 2>"$err" &
  local pid=$!
  local elapsed=0
  while kill -0 "$pid" 2>/dev/null; do
    if (( elapsed >= secs )); then
      kill "$pid" 2>/dev/null
      sleep 1
      kill -9 "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      _run_rc=124
      echo "error: timed out after ${secs}s: $*" >>"$err"
      set -e
      return 0
    fi
    sleep 1
    elapsed=$((elapsed + 1))
  done
  wait "$pid"
  _run_rc=$?
  set -e
  return 0
}

is_vault_lock_err() {
  local errf="$1"
  [[ -f "$errf" ]] || return 1
  grep -qiE 'lock:|Resource temporarily unavailable|os error 35|WouldBlock' "$errf" 2>/dev/null
}

# Prefer util-linux flock when present; else mkdir-based lock with stale PID reclaim.
# Never leave a bare empty step.lock as the exclusive lock (macOS flock(1) absent).
acquire_step_lock() {
  if command -v flock >/dev/null 2>&1; then
    exec 9>"$LOCKFILE"
    if ! flock -n 9; then
      return 1
    fi
    return 0
  fi
  local lockdir="${LOCKFILE}.d"
  if mkdir "$lockdir" 2>/dev/null; then
    echo "$$" >"$lockdir/pid"
    # shellcheck disable=SC2064
    trap 'rm -rf "'"$lockdir"'"' EXIT INT TERM
    return 0
  fi
  local oldpid=""
  if [[ -f "$lockdir/pid" ]]; then
    oldpid=$(cat "$lockdir/pid" 2>/dev/null || true)
  fi
  if [[ -n "$oldpid" ]] && ! kill -0 "$oldpid" 2>/dev/null; then
    rm -rf "$lockdir"
    if mkdir "$lockdir" 2>/dev/null; then
      echo "$$" >"$lockdir/pid"
      # shellcheck disable=SC2064
      trap 'rm -rf "'"$lockdir"'"' EXIT INT TERM
      return 0
    fi
  fi
  return 1
}

record_skip() {
  local reason="$1"
  echo "{\"kind\":\"live_dogfood_step\",\"skipped\":true,\"reason\":\"${reason}\",\"at\":\"$(date -u +%Y-%m-%dT%H:%M:%SZ)\"}" >>"$METRICS"
  echo "soak skipped: ${reason}" >&2
}

if ! acquire_step_lock; then
  record_skip "step_lock_held"
  exit 0
fi

if [[ ! -f "$VAULT/vault.sqlite3" ]]; then
  "$BIN" --vault "$VAULT" init
fi

# Large dogfood vaults need headroom; SQLite fails with "database or disk is full".
MIN_FREE_KB="${TV_MIN_FREE_KB:-5242880}" # 5 GiB default
avail_kb=$(df -k "$VAULT" | awk 'NR==2 {print $4}')
if [[ -n "$avail_kb" && "$avail_kb" =~ ^[0-9]+$ ]] && (( avail_kb < MIN_FREE_KB )); then
  echo "error: free space ${avail_kb}KB on vault volume < ${MIN_FREE_KB}KB (TV_MIN_FREE_KB); free disk before soak" >&2
  record_skip "disk_low_${avail_kb}kb"
  exit 1
fi

# Defer run_count bump until we know we are not soft-skipping on vault lock.
prev_run=0
if [[ -f "$COUNTER" ]]; then
  prev_run=$(cat "$COUNTER" 2>/dev/null || echo 0)
  [[ "$prev_run" =~ ^[0-9]+$ ]] || prev_run=0
fi
run=$((prev_run + 1))

ROOT_ARGS=()
# shellcheck disable=SC2206
for r in $ROOTS_RAW; do
  ROOT_ARGS+=(--root "$r")
done
INGEST_ARGS=("${ROOT_ARGS[@]}")
if [[ -n "${TV_PROVIDERS:-}" ]]; then
  # shellcheck disable=SC2206
  for p in $TV_PROVIDERS; do
    INGEST_ARGS+=(--provider "$p")
  done
fi

start_ts=$(date -u +%Y-%m-%dT%H:%M:%SZ)
start_s=$(date +%s)

ingest_rc=0
attempt=1
while true; do
  set +e
  "$BIN" --json --vault "$VAULT" ingest "${INGEST_ARGS[@]}" \
    >"$STATE_DIR/last-ingest.json" 2>"$STATE_DIR/last-ingest.err"
  ingest_rc=$?
  set -e
  if [[ "$ingest_rc" -eq 0 ]]; then
    break
  fi
  if is_vault_lock_err "$STATE_DIR/last-ingest.err" && (( attempt < LOCK_RETRIES )); then
    echo "soak: vault lock busy (attempt ${attempt}/${LOCK_RETRIES}), sleep ${LOCK_SLEEP}s" >&2
    sleep "$LOCK_SLEEP"
    attempt=$((attempt + 1))
    continue
  fi
  break
done

# Soft-skip: lock still held after retries — do not burn run_count or fail launchd.
if [[ "$ingest_rc" -ne 0 ]] && is_vault_lock_err "$STATE_DIR/last-ingest.err"; then
  record_skip "vault_lock_busy"
  exit 0
fi

echo "$run" >"$COUNTER"

rebuild_rc=0
if [[ "$RUN_REBUILD" == "1" ]]; then
  set +e
  "$BIN" --json --vault "$VAULT" rebuild >"$STATE_DIR/last-rebuild.json" 2>"$STATE_DIR/last-rebuild.err"
  rebuild_rc=$?
  set -e
fi

do_verify=0
if (( VERIFY_EVERY <= 1 )) || (( run % VERIFY_EVERY == 0 )); then
  do_verify=1
fi

verify_rc=0
if [[ "$do_verify" -eq 1 ]]; then
  set +e
  "$BIN" --json --vault "$VAULT" verify >"$STATE_DIR/last-verify.json" 2>"$STATE_DIR/last-verify.err"
  verify_rc=$?
  set -e
else
  rm -f "$STATE_DIR/last-verify.json"
fi

# Status does COUNT(*) over large tables and holds exclusive vault.lock.
# Cap wall time so the next hourly tick is not blocked for hours.
rm -f "$STATE_DIR/last-status.json"
if [[ "$STATUS_TIMEOUT" -gt 0 ]]; then
  run_with_timeout "$STATUS_TIMEOUT" "$STATE_DIR/last-status.json" "$STATE_DIR/last-status.err" -- \
    "$BIN" --json --vault "$VAULT" status
  # On timeout/empty, leave last-status empty; metrics tolerates nulls.
  if [[ "$_run_rc" -ne 0 ]] || [[ ! -s "$STATE_DIR/last-status.json" ]]; then
    : >"$STATE_DIR/last-status.json"
  fi
fi

end_s=$(date +%s)

export TV_STEP_RUN="$run"
export TV_STEP_TARGET="$TARGET"
export TV_STEP_AT="$start_ts"
export TV_STEP_DUR=$((end_s - start_s))
export TV_STEP_INGEST_RC="$ingest_rc"
export TV_STEP_REBUILD_RC="$rebuild_rc"
export TV_STEP_VERIFY_RAN="$do_verify"
export TV_STEP_VERIFY_RC="$verify_rc"
export TV_STEP_STATE="$STATE_DIR"
export TV_STEP_METRICS="$METRICS"

python3 <<'PY'
import json, os
from pathlib import Path

state = Path(os.environ["TV_STEP_STATE"])
metrics_path = Path(os.environ["TV_STEP_METRICS"])

def load(name):
    p = state / name
    if not p.exists() or p.stat().st_size < 2:
        return None
    try:
        return json.loads(p.read_text())
    except Exception:
        return None

status = load("last-status.json") or {}
verify = load("last-verify.json") or {}
ingest_root = load("last-ingest.json") or {}
# CLI wraps payload as {"ingest": {...}, "derived": {...}}
ingest = ingest_root
if isinstance(ingest_root, dict) and isinstance(ingest_root.get("ingest"), dict):
    ingest = ingest_root["ingest"]

ingest_summary = {}
if isinstance(ingest, dict):
    for k in ("sources_processed", "errors", "stats", "total", "run_id"):
        if k in ingest:
            if k == "errors" and isinstance(ingest[k], list):
                ingest_summary["error_count"] = len(ingest[k])
            else:
                ingest_summary[k] = ingest[k]
    if "stats" in ingest and isinstance(ingest["stats"], dict):
        ingest_summary["stats"] = {
            sk: ingest["stats"].get(sk)
            for sk in (
                "observed",
                "inserted",
                "normalized",
                "failed",
                "excluded",
                "quarantined",
                "unknown",
                "previously_seen",
            )
        }

row = {
    "kind": "live_dogfood_step",
    "run": int(os.environ["TV_STEP_RUN"]),
    "target_runs": int(os.environ["TV_STEP_TARGET"]),
    "at": os.environ["TV_STEP_AT"],
    "duration_sec": int(os.environ["TV_STEP_DUR"]),
    "ingest_rc": int(os.environ["TV_STEP_INGEST_RC"]),
    "rebuild_rc": int(os.environ["TV_STEP_REBUILD_RC"]),
    "verify_ran": os.environ["TV_STEP_VERIFY_RAN"] == "1",
    "verify_rc": int(os.environ["TV_STEP_VERIFY_RC"]),
    "verify_ok": verify.get("ok") if verify else None,
    "verify_raw_count": verify.get("raw_count") if verify else None,
    "sqlite_hwm_issues": verify.get("sqlite_hwm_issues") if verify else None,
    "tool_half_orphans": verify.get("tool_half_orphans") if verify else None,
    "raw_hash_mismatches": verify.get("raw_hash_mismatches") if verify else None,
    "status": {
        "raw_records": status.get("raw_records"),
        "sources": status.get("sources"),
        "schema_user_version": status.get("schema_user_version"),
        "contract_version": status.get("contract_version"),
    },
    "ingest_summary": ingest_summary,
    "privacy": "no raw payloads or session text",
}
with metrics_path.open("a") as f:
    f.write(json.dumps(row, separators=(",", ":")) + "\n")
print(json.dumps({
    "run": row["run"],
    "target": row["target_runs"],
    "ingest_rc": row["ingest_rc"],
    "verify_ran": row["verify_ran"],
    "verify_rc": row["verify_rc"],
    "verify_ok": row["verify_ok"],
    "raw_records": row["status"].get("raw_records"),
}, indent=2))
PY

echo "soak run ${run}/${TARGET} vault=${VAULT} ingest_rc=${ingest_rc} verify_rc=${verify_rc}" >&2

if [[ "$do_verify" -eq 1 ]]; then
  # Preserve verify semantics: 0 clean, 2 warnings, 3 hard fail
  exit "$verify_rc"
fi
if [[ "$ingest_rc" -ne 0 ]]; then
  exit 1
fi
exit 0
