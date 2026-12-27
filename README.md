# trace-vault (Blood port)

Full Blood + C-shim port of private `joe-broadhead/trace-vault` (`9431342`), built for **tiny binary size**, **low RSS**, **fast incremental ingest**, and **100% on-disk/contract compatibility** with Rust `trace-vault 1.0.0`.

## Highlights (Apple M5, macOS arm64, Blood `0.0.19`, `--release --opt z --lto full`)

- **23.4× smaller binary**: **`243,608 B` (`0.23 MiB`)** vs Rust `5,708,704 B` (`5.44 MiB`).
- **Tier L (`30,000+` events, `11.06 MiB`, 172 files)**:
  - `ingest_noop`: **`23.27 ms`** vs `2,451.36 ms` (**105.3× faster**, **7.9× lower RSS**, **354× fewer instructions**)
  - `backup`: **`172.69 ms` / `2.44 MiB` RSS** vs `1,647.35 ms` / `221.83 MiB` RSS (**9.5× faster**, **91.0× lower RSS**)
  - `verify`: **`224.30 ms` / `3.03 MiB` RSS** vs `857.47 ms` / `231.58 MiB` RSS (**3.8× faster**, **76.4× lower RSS**)
  - `export`: **`47.05 ms` / `2.62 MiB` RSS** vs `154.20 ms` / `86.89 MiB` RSS (**3.3× faster**, **33.1× lower RSS**)
  - `ingest_full`: **`5,386 ms` / `9.27 MiB` RSS** vs `6,633 ms` / `22.61 MiB` RSS (**1.23× faster**, **2.44× lower RSS**)
  - `rebuild`: **`1,140 ms`** vs `2,528 ms` (**2.22× faster**, **2.31× fewer instructions**)
  - `usage`: **`15.56 ms`** vs `79.43 ms` (**5.10× faster**)
  - `context_pack`: **`14.47 ms`** vs `62.99 ms` (**4.35× faster**)
  - `lineage`: **`13.74 ms`** vs `60.69 ms` (**4.42× faster**)
  - `sessions`: **`16.21 ms`** vs `63.16 ms` (**3.90× faster**)
  - `search` (FTS5): **`32.08 ms`** vs `62.63 ms` (**1.95× faster**)

## Full Compatibility & Architecture

- **Zero external Blood dependencies** (`deps: []`); links system `sqlite3` on macOS SDK (`sqlite3`, `dl`, `pthread` on Linux).
- **Schema V1–V5 (`vault.sqlite3`, `user_version = 5`, `application_id = 0`)**: all 28 tables (including `search_fts` FTS5 `porter`), 9 indexes, bidirectional Rust ↔ Blood readable/writable vaults.
- **`context-pack.v1`**: closed schema, canonical UTF-8-byte-order JSON, verified `pack_id` (`cp_<sha256[:32]>`) and `integrity.hex`, `[trace-vault:handoff v1 ...]` markers, live-verified with `harness-relay-blood handoff`.
- **13 registered adapters**: `claude-code`, `codex`, `dsh`, `goose`, `grok`, `hermes`, `openclaw`, `opencode`, `pi`, `pi-durable`, `prime`, `reference`, `reference-sqlite` (plus aliases `claude` → `claude-code`, `opencode2` → `opencode`).
- **33 CLI subcommands**, global `--vault` / `TRACE_VAULT_DIR`, `--json`, `--ndjson`, `-V`/`--version`, `-h`/`--help`, exit codes `0..5`.
- **Privacy & security**: owner-only `0o700`/`0o600` modes, `flock` `vault.lock`, fail-closed `aes-256-gcm-v1` (`TV01 || nonce[12] || ct+tag`) encryption, single-pass zero-regex secret redaction (`redact_text`), cascade provenance deletion with anti-resurrection tombstones.
- **Portable SHA-256 + zstd**: macOS CommonCrypto hardware SHA-256 with portable C fallback on Linux; lazy `dlopen`ed `libzstd` for streaming `dsh` `.jsonl.zstd` decompression.

## Layout

```text
workspace.blood         Blood workspace (single package: tv)
tv/
  package.blood         Manifest (deps: [], macOS + Linux Link blocks)
  native.blood          extern service TvSys (tv_cli_main)
  main.blood            CLI entrypoint (std.os.args() -> tv_cli_main)
  tests.blood           End-to-end Blood test suite over all 12 fixtures
  tv_common.h           Shared C contracts
  tv_crypto.c           Streaming SHA-256, AES-256-GCM, UUID v4, RFC 3339, lazy libzstd, FS/flock
  tv_json.c             JSON DOM, canonical UTF-8 serializer, single-pass redactor, handoff parser
  tv_store.c            Migrations V1-V5, FTS5, commit_batch, rebuild, verify, context-pack, backup/restore/export/delete
  tv_adapters.c         All 13 provider IDs + conformance runner
  tv_ingest.c           Discovery, single-fd JSONL, zero-sleep SQLite snapshots, dsh zstd, enroll, 33-cmd CLI dispatch
fixtures/providers/     12 synthetic provider fixtures
bench/compare.py        Interleaved Rust-vs-Blood benchmark suite (tiers F/S/M/L)
bench/compare-{M,L}.json Saved benchmark results
```

## Build & Test

```sh
# macOS (links universal SDK /usr/lib/libsqlite3.dylib; zero Homebrew dylib needed)
# Linux (requires clang, libsqlite3-dev)
blood check
blood test --timeout 180 --all-errors
blood build --release --opt z --lto full tv.main -o tv/trace-vault

# Benchmark vs Rust trace-vault
python3 bench/compare.py --tier M --repeats 5 --mode both
python3 bench/compare.py --tier L --repeats 3 --mode both
```
