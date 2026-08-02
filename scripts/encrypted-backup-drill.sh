#!/usr/bin/env bash
# Encrypted-backup qualification drill (audit re-P0-15).
# Fixture-only; does not touch live dogfood vaults.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
BIN="${TRACE_VAULT_BIN:-$ROOT/target/release/trace-vault}"
if [[ ! -x "$BIN" ]]; then
  cargo build --locked --release -p tv-cli
  BIN="$ROOT/target/release/trace-vault"
fi
WORKDIR=$(mktemp -d /tmp/tv-enc-bak.XXXXXX)
REPORT="${1:-$ROOT/dist/encrypted-backup-drill.json}"
mkdir -p "$(dirname "$REPORT")"
V1="$WORKDIR/v1"
BAK="$WORKDIR/bak"
V2="$WORKDIR/v2"
mkdir -p "$BAK"

"$BIN" --vault "$V1" init
"$BIN" --vault "$V1" encrypt-key >/dev/null
# Force at least one AES-GCM blob (payload above 64KiB inline threshold).
BIG="$WORKDIR/bigprov"
mkdir -p "$BIG"
python3 -c "
import json, pathlib
p=pathlib.Path('$BIG')/'session.jsonl'
body='x'*80000
p.write_text(json.dumps({'type':'message','id':'big1','body':body})+'\n')
"
"$BIN" --vault "$V1" ingest --root "$BIG" --root fixtures/providers >/dev/null
BLOB_N=$(find "$V1/blobs" -type f 2>/dev/null | wc -l | tr -d ' ')
if [[ "${BLOB_N}" -lt 1 ]]; then
  echo "error: expected aes-gcm blob files under vault/blobs" >&2
  exit 1
fi
"$BIN" --vault "$V1" verify >/dev/null
REP=$("$BIN" --json --vault "$V1" backup --out "$BAK")
FROM=$(printf '%s' "$REP" | python3 -c "import json,sys; print(json.load(sys.stdin)['path'])")
BASE=$(basename "$FROM" .sqlite3)
MAN="$BAK/${BASE}.manifest.json"
test -f "$MAN"
python3 - "$FROM" "$MAN" "$V1" <<'PY'
import json,sys,hashlib,pathlib
db, man, vault = map(pathlib.Path, sys.argv[1:4])
m=json.loads(man.read_text())
h=hashlib.sha256(db.read_bytes()).hexdigest()
assert m.get("sqlite_sha256")==h, (m.get("sqlite_sha256"), h)
enc = m.get("encryption_enabled")
assert enc is True or enc == 1 or str(enc).lower() in ("true","1"), enc
blobs=list((vault/"blobs").rglob("*"))
assert any(p.is_file() for p in blobs), "no blob files"
print("manifest_ok", h[:16], "enc", enc, "blob_files", sum(1 for p in blobs if p.is_file()))
PY
# Key must travel with encrypted backup recovery (audit re-P1-2).
export TRACE_VAULT_KEY_FILE="$V1/keys/master.key"
test -f "$TRACE_VAULT_KEY_FILE"
"$BIN" --vault "$V1" restore --from "$FROM" --to "$V2"
# Install key into restored vault path for subsequent verify.
mkdir -p "$V2/keys"
cp -f "$TRACE_VAULT_KEY_FILE" "$V2/keys/master.key"
"$BIN" --vault "$V2" verify >/dev/null
RBN=$(find "$V2/blobs" -type f 2>/dev/null | wc -l | tr -d ' ')
test "${RBN}" -ge 1
python3 - "$REPORT" "$FROM" "$MAN" <<'PY'
import json,sys,pathlib
out, db, man = sys.argv[1:4]
m=json.loads(pathlib.Path(man).read_text())
json.dump({
  "kind":"encrypted_backup_drill",
  "privacy":"fixture-only",
  "passed": True,
  "backup_basename": pathlib.Path(db).name,
  "manifest_encryption_enabled": m.get("encryption_enabled"),
  "manifest_sha256_prefix": (m.get("sqlite_sha256") or "")[:16],
  "requires_aes_gcm_blob": True,
}, open(out,"w"), indent=2)
print(json.dumps({"passed":True}, indent=2))
PY
rm -rf "$WORKDIR"
echo "==> encrypted-backup-drill ok -> $REPORT"
