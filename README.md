# trace-vault (Blood 0.0.25)

Private, read-only evidence vault for agent work traces, implemented in **real Blood `0.0.25`** (`7,854` lines / `90.4%`) over a **strictly `< 1,000`-line thin C shim** (`tv/c/`, `838` lines / `9.6%`) wrapping `libsqlite3` + FTS5, OpenSSL `libcrypto`, `libzstd`, and POSIX syscalls.

## Architecture & Quality Guarantees

- **Real Blood-vs-thin-C boundary** (CI-gated `< 1,000` C LOC, zero warnings under `-Wall -Wextra -Wformat=2 -Wshadow -Wconversion -Wstrict-prototypes -Wmissing-prototypes -Wundef -Werror`):
  - `tv/c/tv_sqlite.c` (`220` L): `libsqlite3` + FTS5, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`, `foreign_keys=ON`, `secure_delete=ON`, `synchronous=FULL`, `journal_mode=WAL`, tuned `cache_size`/`mmap_size`/`wal_autocheckpoint`/`journal_size_limit`, online backup snapshot (`journal_mode=DELETE` on backup copy).
  - `tv/c/tv_crypto.c` (`165` L): OpenSSL `EVP_aes_256_gcm` (`TV02` with HKDF-SHA256 per-blob DEK + mandatory AAD + checked `RAND_bytes` + `OPENSSL_cleanse` + `CRYPTO_memcmp`) + streaming `EVP_Digest*` SHA-256. No hand-rolled crypto.
  - `tv/c/tv_zstd.c` (`86` L): streaming `libzstd` with strict zip-bomb output cap and strict `r == 0` EOF check (rejects corrupt/truncated frames).
  - `tv/c/tv_posix.c` (`291` L): `openat` + `O_NOFOLLOW` + `O_EXCL` `0600` atomic `fsync`ed writes, `mkdir` `0700`, `flock`, `lstat`/`fstat`, `realpath`, signal handling.
  - `tv/c/tv_abi.h` (`76` L): shared thin-C ABI header.
- **Zero `.Net` capability and zero network symbols** (compile-time enforced in `tv/package.blood` and CI-gated by `make seal`).
- **Direct `std.os.args()` CLI** (`tv/cli.blood`): all 33 subcommands, exit codes `0..5`, zero delimiter packing, rejects unknown/wrong-subcommand flags with exit `2`.
- **Schema V1–V5 (`vault.sqlite3`, `user_version = 5`, `application_id = 0`)**: fail-closed on newer `user_version`.
- **Zero plaintext leak under `encrypt-key` (`aes-256-gcm-v2` / `TV02`)**: `raw_records.native_json = NULL`, `events.payload_json` holds only `blob_ref`, no plaintext `search_docs`/`search_fts`/`turns.summary` unless explicitly opted in with `rebuild --allow-plaintext-fts`.
- **Comprehensive linear-time redaction** (`tv/redact.blood`): JSON, escaped JSON, nested objects, YAML/multiline, dotenv, PEM private keys, URL userinfo, `Authorization` headers, modern AI/cloud token prefixes (`sk-proj-`, `sk-ant-`, `github_pat_`, `xox[baprs]-`, AWS/GCP/GitLab/Stripe/JWT/Telegram), typed `[REDACTED:<rule>]`, idempotent.
- **10-invariant `verify`**: SQLite `integrity_check`, FK errors, inline/event/blob SHA-256, encryption boundary, bi-directional relative `blobs/<hh>/<sha256>` checks, O(N) `search_docs`↔`search_fts` parity, tombstone leaks, graph/handoff cycle checks, cursor mismatch.
- **Manifest-verified bundle `backup`/`restore`**: snapshots `vault.sqlite3` + all live `blobs/` + `manifest.json` (`sqlite_sha256`, `blobs[]`, `key_fingerprint`); `master.key` excluded unless `--include-key-dangerously`; staged atomic adopt, refuses non-empty `--to`, runs full `verify` before adopt.
- **Transitive dual-provenance `delete`**: cascades across `handoff` edges, preserves sibling dual-provenance `occurrences`, deletes `blobs` rows inside the same transaction, drains unlinks via `openat`+`unlinkat`, runs FTS5 `optimize`, `VACUUM`, and `wal_checkpoint(TRUNCATE)`.
- **13 registered adapters + aliases** (`claude`→`claude-code`, `opencode2`→`opencode`): includes OpenCode v1+v2 (`session_v2`/`session_message`/`event` + role-inherited `part`), Goose `toolRequest`/`toolResponse`, OpenClaw `subagent_runs`, Pi-Durable `parent.conversationId`, Grok `costUsdTicks` cumulative dedup, universal tool pairing, real SQLite HWM cursors, and honest `conformance` failing on zero emissions / unknown-only lines.
- **Real `enroll` / `sync --enrolled` / `watch`**: honors `--exclude-root`, `--include-bots`, `--provider-interval`, `bootstrap: in_progress -> complete`, `enrollment.json`, bounded `TV_MAX_RECORD_BYTES` `pread` reader, mid-file JSONL rewrite detection, and signal-aware streaming `watch`.

## Measured Numbers (Apple Silicon, macOS arm64, Blood `0.0.25`, `--release --opt z --lto full --strip-blame`)

- **Release binary size:** **`626,552 B` (`0.60 MiB`)** (zero network symbols; links only `libsqlite3`, `libcrypto`, `libzstd`, `libSystem`).
- **Tests:** `15/15` native, `15/15` `--asan`, `15/15` `--ubsan`, `12/12` adapter conformance.
- **Tier M (`92` files, `2.76 MiB`, parity-gated, `5` repeats, `--blood-only` — no Rust baseline binary present locally):**

| Workload | Median Wall | IQR | p95 | Max RSS | Instructions |
|---|---:|---:|---:|---:|---:|
| `version` | `11.91 ms` | `1.27 ms` | `14.45 ms` | `1.86 MiB` | `26.4 M` |
| `init` | `22.82 ms` | `0.00 ms` | `22.82 ms` | `5.59 MiB` | `77.2 M` |
| `ingest_full` | `689.95 ms` | `0.00 ms` | `689.95 ms` | `56.92 MiB` | `7,770.8 M` |
| `ingest_noop` | `27.94 ms` | `1.18 ms` | `29.51 ms` | `5.66 MiB` | `128.4 M` |
| `rebuild` | `292.00 ms` | `23.49 ms` | `300.38 ms` | `65.08 MiB` | `4,136.1 M` |
| `search` | `17.68 ms` | `6.16 ms` | `23.43 ms` | `4.34 MiB` | `96.9 M` |
| `sessions` | `13.64 ms` | `0.95 ms` | `14.10 ms` | `6.14 MiB` | `40.5 M` |
| `lineage` | `11.86 ms` | `1.26 ms` | `12.46 ms` | `2.83 MiB` | `33.5 M` |
| `usage` | `13.91 ms` | `1.22 ms` | `15.26 ms` | `5.44 MiB` | `44.1 M` |
| `context_pack` | `16.01 ms` | `1.02 ms` | `18.02 ms` | `5.58 MiB` | `58.8 M` |
| `verify` | `119.75 ms` | `6.85 ms` | `125.99 ms` | `43.95 MiB` | `1,362.2 M` |
| `export --include-raw` | `237.71 ms` | `8.84 ms` | `255.77 ms` | `53.86 MiB` | `3,132.3 M` |
| `backup` (DB + blobs + manifest) | `131.81 ms` | `33.67 ms` | `141.42 ms` | `82.55 MiB` | `875.3 M` |

*Note: Previous `bench/compare-{M,L}.json` artifacts were captured against an older prototype and are not comparable to the hardened `v2` workload above.*

## Build, Test & Benchmark

```sh
# macOS: brew install openssl zstd  (libsqlite3 comes from macOS SDK)
# Ubuntu: sudo apt-get install clang libsqlite3-dev libssl-dev libzstd-dev
make ci

# Benchmark Blood-only (or add --rust /path/to/rust-trace-vault --mode both for interleaved A/B)
python3 bench/compare.py --tier M --repeats 5 --blood-only
```
