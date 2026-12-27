# AGENTS.md

`trace-vault` is a **private, read-only evidence vault for agent work traces**, implemented in **Blood + a thin C shim** (`tv/`).

## Layout
- `workspace.blood` — Blood workspace (`tv`)
- `tv/` — Blood CLI entrypoint (`main.blood`, `native.blood`, `tests.blood`, `package.blood`) and modular C core (`tv_common.h`, `tv_crypto.c`, `tv_json.c`, `tv_store.c`, `tv_adapters.c`, `tv_ingest.c`)
- `fixtures/providers/` — 12 synthetic provider fixtures
- `bench/` — reproducible Rust-vs-Blood benchmark harness (`compare.py`, `compare-M.json`, `compare-L.json`)
- `docs/` — MkDocs site source

## Commands
- `blood check`
- `TRACE_VAULT_FIXTURES_DIR=$PWD/fixtures/providers blood test --timeout 180 --all-errors`
- `blood build --release --opt z --lto full tv.main -o tv/trace-vault`
- `make ci`

## Invariants
- Read-only toward native agent stores (`file:...?mode=ro` snapshots).
- Zero silent drops (`complete` / `partial` / `unknown` / `excluded` / `quarantined` / `failed`).
- Owner-only `0o700`/`0o600` modes, fail-closed AES-256-GCM encryption, redacted FTS5.
- Rust baseline (`9431342`) is archived at branch `rust-archive` and tag `rust-archive-9431342`.
