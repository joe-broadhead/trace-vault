#!/usr/bin/env bash
# Fail if prohibited dependency edges appear in Cargo.toml files.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
# domain must not depend on store/ingest/adapters/cli
if rg -n 'tv-store|tv-ingest|tv-adapters|tv-cli' "$root/crates/tv-domain/Cargo.toml"; then
  echo "tv-domain has prohibited deps" >&2
  exit 1
fi
# store must not depend on ingest/cli
if rg -n 'tv-ingest|tv-cli' "$root/crates/tv-store/Cargo.toml"; then
  echo "tv-store has prohibited deps" >&2
  exit 1
fi
# adapters must not depend on ingest/cli
if rg -n 'tv-ingest|tv-cli' "$root/crates/tv-adapters/Cargo.toml"; then
  echo "tv-adapters has prohibited deps" >&2
  exit 1
fi
echo "dependency boundaries ok"
