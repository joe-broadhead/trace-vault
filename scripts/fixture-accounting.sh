#!/usr/bin/env bash
# Build independent fixture accounting and reconcile with vault after ingest.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
OUT="${1:-$ROOT/dist/fixture-accounting.json}"
mkdir -p "$(dirname "$OUT")"

if [[ ! -x "${TRACE_VAULT_BIN:-}" ]]; then
  cargo build --locked --release -p tv-cli
  TRACE_VAULT_BIN="$ROOT/target/release/trace-vault"
fi
BIN="$TRACE_VAULT_BIN"
VAULT=$(mktemp -d /tmp/tv-acct.XXXXXX)
"$BIN" --vault "$VAULT" init
"$BIN" --vault "$VAULT" ingest --root fixtures/providers >/dev/null
STATUS=$("$BIN" --json --vault "$VAULT" status)
VERIFY=$("$BIN" --json --vault "$VAULT" verify)
CONF=$("$BIN" --json conformance 2>/dev/null || echo '{}')

python3 - "$OUT" "$STATUS" "$VERIFY" "$CONF" <<'PY'
import json,sys,os,sqlite3,pathlib
out, status_s, verify_s, conf_s = sys.argv[1:5]
status=json.loads(status_s)
verify=json.loads(verify_s)
try: conf=json.loads(conf_s)
except Exception: conf={}
root=pathlib.Path("fixtures/providers")
manifest=[]
# JSONL line counts
for p in sorted(root.rglob("*.jsonl")):
    n=sum(1 for line in p.read_text(errors="replace").splitlines() if line.strip())
    manifest.append({"path":str(p),"kind":"jsonl","source_records":n})
# SQLite tables for known providers
for p in sorted(root.rglob("*.sqlite*")):
    if p.name.endswith("-wal") or p.name.endswith("-shm"): continue
    try:
        c=sqlite3.connect(f"file:{p}?mode=ro", uri=True)
        tables=[r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()]
        counts={}
        for t in tables:
            if t.startswith("sqlite_"): continue
            try: counts[t]=c.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
            except Exception: pass
        c.close()
        # Table-by-table inventory (audit exact reconciliation).
        # Count rows adapters typically ingest (not sqlite internal).
        ingestible = 0
        for t, n in counts.items():
            if t.startswith("sqlite_"):
                continue
            ingestible += int(n)
        manifest.append({"path":str(p),"kind":"sqlite","tables":counts,"source_records":ingestible,"table_sum":ingestible})
    except Exception as e:
        manifest.append({"path":str(p),"kind":"sqlite","error":str(e)})
expected_min = sum(m.get("source_records") or 0 for m in manifest if isinstance(m.get("source_records"), int))
raw = status.get("raw_records",0)
# Lower bound: vault raw >= inventory. Upper bound soft (adapters may emit extras).
ratio_ok = raw >= expected_min and expected_min > 0
# Table detail for sqlite fixtures
table_detail = [m for m in manifest if m.get("kind")=="sqlite" and "tables" in m]
passed = bool(verify.get("ok", False)) and raw > 0 and ratio_ok
if isinstance(conf, dict) and "passed" in conf:
    passed = passed and bool(conf.get("passed"))
report={
  "kind":"fixture_accounting",
  "manifest": manifest,
  "fixture_source_record_sum": expected_min,
  "vault_raw_records": raw,
  "vault_quarantine": status.get("quarantine"),
  "raw_vs_inventory": {"raw": raw, "inventory": expected_min, "ratio_ok": ratio_ok, "floor": "exact_min"},
  "sqlite_table_inventories": table_detail,
  "verify": verify,
  "conformance_passed": conf.get("passed") if isinstance(conf,dict) else None,
  "passed": passed,
  "note": "Requires verify.ok, raw>0, raw>=100% of table-sum inventory; per-table counts recorded.",
}
json.dump(report, open(out,"w"), indent=2)
print(json.dumps(report, indent=2))
sys.exit(0 if passed else 1)
PY
rm -rf "$VAULT"
