#!/usr/bin/env bash
# Generate THIRD_PARTY_NOTICES.md from cargo metadata.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/THIRD_PARTY_NOTICES.md}"
DATE_UTC="$(date -u +%Y-%m-%d)"

cd "$ROOT"

# Prefer --locked; fall back if lock is briefly stale after a version-only bump.
META_FILE="$(mktemp)"
trap 'rm -f "$META_FILE"' EXIT
if ! cargo metadata --format-version 1 --locked >"$META_FILE" 2>/dev/null; then
  cargo metadata --format-version 1 >"$META_FILE"
fi

python3 - "$OUT" "$DATE_UTC" "$META_FILE" <<'PY'
import json, sys

out_path, date_utc, meta_path = sys.argv[1], sys.argv[2], sys.argv[3]
with open(meta_path, encoding="utf-8") as f:
    meta = json.load(f)

lines = [
    "# Third-party notices",
    "",
    f"Generated from `cargo metadata` on {date_utc}.",
    "",
    "This project depends on the following crates (direct and transitive).",
    "License strings are as reported by each package on crates.io / Cargo.toml.",
    "See also `LICENSE-APACHE` and `LICENSE-MIT` for this project's dual license.",
    "",
]

for p in sorted(meta["packages"], key=lambda x: x["name"].lower()):
    name = p.get("name") or "UNKNOWN"
    version = p.get("version") or "?"
    lic = p.get("license") or "UNKNOWN"
    lines.append(f"- **{name}** {version} — {lic}")

lines.append("")
with open(out_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print(f"wrote {out_path} ({len(meta['packages'])} packages)")
PY
