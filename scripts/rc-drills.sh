#!/usr/bin/env bash
# Private RC drills: backup/restore + schema upgrade path (fixture-backed).
# Does not change GitHub visibility or publish packages.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib/common.sh"
ensure_bin
WORKDIR=$(mktemp -d /tmp/tv-rc-drills.XXXXXX)
trap 'rm -rf "$WORKDIR"' EXIT
REPORT="${1:-$ROOT/dist/rc-drills-report.json}"
mkdir -p "$(dirname "$REPORT")"
echo "==> rc-drills workdir=$WORKDIR"

V1="$WORKDIR/v1"
V2="$WORKDIR/v2-restored"
BAK="$WORKDIR/backup"
mkdir -p "$BAK"

"$BIN" --vault "$V1" init
"$BIN" --vault "$V1" ingest --root fixtures/providers >/dev/null
"$BIN" --vault "$V1" verify
S1=$("$BIN" --json --vault "$V1" status)
FROM=$(backup_path "$V1" "$BAK")
test -f "$FROM/manifest.json"
test -f "$FROM/vault.sqlite3"
test -d "$FROM/blobs"
"$BIN" --vault "$V1" restore --from "$FROM" --to "$V2"
"$BIN" --vault "$V2" verify
S2=$("$BIN" --json --vault "$V2" status)
"$BIN" --vault "$V2" rebuild >/dev/null
"$BIN" --vault "$V2" verify

# Second ingest cycle (upgrade/churn simulation: re-ingest + verify)
"$BIN" --vault "$V1" ingest --root fixtures/providers >/dev/null
"$BIN" --vault "$V1" verify
S3=$("$BIN" --json --vault "$V1" status)

python3 - "$REPORT" "$S1" "$S2" "$S3" "$FROM" <<'PY'
import json,sys
out,s1,s2,s3,bak=sys.argv[1:6]
r={
  "kind":"rc_drills",
  "privacy":"fixture-only",
  "backup_path_basename": bak.split("/")[-1],
  "status_v1": json.loads(s1),
  "status_restored": json.loads(s2),
  "status_after_reingest": json.loads(s3),
  "checks": {
    "restore_verify": True,
    "reingest_verify": True,
    "raw_records_v1": json.loads(s1).get("raw_records"),
    "raw_records_restored": json.loads(s2).get("raw_records"),
  },
  "passed": True,
}
# soft equality: restored should match pre-backup counts
if r["checks"]["raw_records_v1"] != r["checks"]["raw_records_restored"]:
    r["passed"]=False
    r["note"]="raw_records mismatch after restore"
with open(out,"w") as f:
    json.dump(r,f,indent=2)
print(json.dumps(r,indent=2))
sys.exit(0 if r["passed"] else 1)
PY
echo "==> rc-drills ok -> $REPORT"
