#!/usr/bin/env bash
# Generate THIRD_PARTY_NOTICES.md from cargo metadata.
#
# Usage: generate-third-party-notices.sh [OUT] [--target <triple>] [--with-texts]
#   OUT           output path (default: THIRD_PARTY_NOTICES.md at the repo root)
#   --target      only the packages that build for this target triple
#   --with-texts  also include each package's own licence and notice files.
#                 Release archives use this: MIT, BSD and Apache-2.0 require
#                 the licence text to accompany a redistributed binary.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/THIRD_PARTY_NOTICES.md"
TARGET=""
WITH_TEXTS=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="${2:?--target needs a triple}"; shift 2 ;;
    --with-texts) WITH_TEXTS=1; shift ;;
    -*) echo "unknown option: $1" >&2; exit 64 ;;
    *) OUT="$1"; shift ;;
  esac
done
DATE_UTC="$(date -u +%Y-%m-%d)"

cd "$ROOT"

META_ARGS=(--format-version 1)
if [[ -n "$TARGET" ]]; then
  META_ARGS+=(--filter-platform "$TARGET")
fi
# Prefer --locked; fall back if lock is briefly stale after a version-only bump.
META_FILE="$(mktemp)"
trap 'rm -f "$META_FILE"' EXIT
if ! cargo metadata "${META_ARGS[@]}" --locked >"$META_FILE" 2>/dev/null; then
  cargo metadata "${META_ARGS[@]}" >"$META_FILE"
fi

python3 - "$OUT" "$DATE_UTC" "$META_FILE" "$TARGET" "$WITH_TEXTS" <<'PY'
import hashlib, json, os, re, sys

out_path, date_utc, meta_path, target, with_texts = sys.argv[1:6]
with open(meta_path, encoding="utf-8") as f:
    meta = json.load(f)

# With --filter-platform, `resolve` holds only what builds for the target.
in_graph = {n["id"] for n in (meta.get("resolve") or {}).get("nodes", [])}
packages = [p for p in meta["packages"] if not in_graph or p["id"] in in_graph]
packages.sort(key=lambda x: (x["name"].lower(), x["version"]))

scope = f" for `{target}`" if target else ""
lines = [
    "# Third-party notices",
    "",
    f"Generated from `cargo metadata`{scope} on {date_utc}.",
    "",
    "This project depends on the following crates (direct and transitive).",
    "License strings are as reported by each package on crates.io / Cargo.toml.",
    "See also `LICENSE-APACHE` and `LICENSE-MIT` for this project's dual license.",
    "",
]

for p in packages:
    name = p.get("name") or "UNKNOWN"
    version = p.get("version") or "?"
    lic = p.get("license") or "UNKNOWN"
    lines.append(f"- **{name}** {version} — {lic}")

if with_texts == "1":
    pattern = re.compile(r"^(licen[cs]e|copying|notice|unlicense)([-._].*)?$", re.I)
    seen = {}
    missing = []
    lines += ["", "## Licence texts", "",
              "Each third-party crate's own licence and notice files, as shipped in the crate.", ""]
    for p in packages:
        if p.get("source") is None:
            continue  # this workspace: see LICENSE-APACHE and LICENSE-MIT
        pkg_dir = os.path.dirname(p["manifest_path"])
        files = sorted(
            f for f in os.listdir(pkg_dir)
            if pattern.match(f) and os.path.isfile(os.path.join(pkg_dir, f))
        )
        label = f"{p['name']} {p['version']}"
        lines += [f"### {label}", ""]
        if not files:
            missing.append(label)
            lines += [f"The crate ships no licence file; its declared licence is `{p.get('license') or 'UNKNOWN'}`.", ""]
            continue
        for fname in files:
            with open(os.path.join(pkg_dir, fname), encoding="utf-8", errors="replace") as f:
                text = f.read().strip("\n")
            digest = hashlib.sha256(text.encode()).hexdigest()
            if digest in seen:
                lines += [f"`{fname}`: identical to {seen[digest]}.", ""]
                continue
            seen[digest] = f"`{fname}` of {label}"
            lines += [f"`{fname}`:", "", "````text", text, "````", ""]
    if missing:
        print("no licence file shipped in: " + ", ".join(missing), file=sys.stderr)

lines.append("")
with open(out_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print(f"wrote {out_path} ({len(packages)} packages)")
PY
