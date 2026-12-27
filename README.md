# trace-vault

<div align="center">

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-yellow.svg)](LICENSE-MIT)
[![Blood](https://img.shields.io/badge/Blood-0.0.25-9E1B32.svg)](https://github.com/anomalyco/blood)
[![C shim](https://img.shields.io/badge/C%20shim-868%20LOC%20(%3C1k)-555555.svg)](tv/c)
[![Binary](https://img.shields.io/badge/binary-661%20KiB-0E8A16.svg)](#measured-performance)
[![Network](https://img.shields.io/badge/network-zero%20symbols-1F6FEB.svg)](#architecture--guarantees)
[![Docs](https://img.shields.io/badge/docs-mkdocs%20material-blue.svg?logo=materialformkdocs&logoColor=white)](https://joe-broadhead.github.io/trace-vault/)
[![CI](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/joe-broadhead/trace-vault/actions/workflows/ci.yml)

</div>

```
  _                           __     __          _ _   
 | |_ _ __ __ _  ___ ___      \ \   / /_ _ _   _| | |_ 
 | __| '__/ _` |/ __/ _ \ _____\ \ / / _` | | | | | __|
 | |_| | | (_| | (_|  __/|_____|\ V / (_| | |_| | | |_ 
  \__|_|  \__,_|\___\___|        \_/ \__,_|\__,_|_|\__|

        Private, read-only evidence vault
              for coding-agent traces.
```

<div align="center">

**Private, read-only evidence vault for coding-agent traces.**
Built in **Blood `0.0.25`** · **zero** third-party Blood deps · **868-line** `-Werror` C11 shim · **zero** network symbols

[Docs](https://joe-broadhead.github.io/trace-vault/) ·
[Quickstart](docs/user/QUICKSTART.md) ·
[Providers](docs/providers/SUPPORT_MATRIX.md) ·
[Context Packs](docs/user/CONTEXT_PACK.md) ·
[Security](SECURITY.md)

</div>

---

## What it does

Point `trace-vault` at your local coding-agent home directories to build a private, read-only, content-addressed SQLite evidence vault:

1. **Read-only ingest** — snapshots native stores safely (`file:...?mode=ro`, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`), rejects symlinks, detects mid-file JSONL rewrites, and advances cursors only inside committed transactions.
2. **Exact provenance & redaction** — immutable `raw_records` + relative `blobs/<hh>/<sha256>`, streaming SHA-256 IDs, and linear-time multi-stage typed secret redaction (`[REDACTED:<rule>]`, idempotent).
3. **Full at-rest encryption (`TV02`)** — OpenSSL `EVP_aes_256_gcm` + HKDF-SHA256 per-blob DEK + mandatory AAD, including atomic in-place **`encrypt-key --migrate`** for existing vaults.
4. **Search, lineage & Context Packs** — rebuildable FTS5 search, session lineage, usage summaries, 10-invariant `verify` (including per-generation JSONL byte-range gap checks), manifest-verified bundle `backup`/`restore`, and `context-pack.v1` handoffs for [`harness-relay`](https://github.com/joe-broadhead/harness-relay).

## Highlights

| | |
|---|---|
| **Tiny Blood binary** | **`676,440 B` (`661 KiB` / `0.65 MiB`)** release (`--opt z --lto full --strip-blame`, macOS arm64) — **`8.44×` smaller** than Rust `1.0.0` (`5.44 MiB`) |
| **Zero Blood deps** | No `deps` field in `tv/package.blood` (zero third-party Blood package dependencies); **zero `.Net` capability** and **zero network symbols** (CI-gated by `make seal`) |
| **Audited thin C shim** | **`868` LOC** (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`), CI-gated `< 1,000` LOC, zero `-Werror` warnings |
| **Full `TV02` encryption** | Eliminates plaintext payloads and FTS (`raw_records.native_json = NULL`, encrypted event blobs, empty `search_docs`/`search_fts`/`turns.summary` unless `--allow-plaintext-fts`); operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite; atomic `encrypt-key --migrate` |
| **13 provider adapters** | Pi, Claude Code, Codex, OpenCode (v1+v2), Grok, Hermes, OpenClaw, Goose, Prime, Pi Durable, dsh (`.jsonl.zst` with strict `r == 0` EOF & zip-bomb cap) |
| **10-invariant `verify`** | SQLite integrity, FKs, inline/event/blob SHA-256, encryption boundary, FTS5 parity, tombstones, handoff cycles, cursor & JSONL byte-range continuity |
| **Safe delete & recovery** | Transitive handoff-cascading dual-provenance `delete` (in-tx `blobs` deletion + `VACUUM` + WAL truncate) and manifest-verified staged `backup`/`restore` |
| **Enrollment & ops** | `enroll` throttling (`enrollment-attempts.json`), `--print-service` / `--install-service` (launchd / systemd templates), signal-aware streaming `watch` |

## Architecture & guarantees

```mermaid
flowchart LR
  SRC[Agent stores\nread-only snapshots] --> ING[tv/ingest.blood\n& tv/adapters.blood]
  ING --> RED[tv/redact.blood\nlinear typed redactor]
  RED --> STO[tv/store.blood\nSQLite V5 + TV02 OpenSSL]
  STO --> OPS[tv/ops.blood\nverify · delete · backup · export]
  STO --> CP[context-pack.v1\nSHA-256 integrity]
  CP --> HR[harness-relay]
```

Thin C shim (`tv/c/`, `868` LOC total):
- `tv_sqlite.c`: `libsqlite3` + FTS5, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`, `secure_delete=ON`, `synchronous=FULL`, `WAL`, `cache_size=-4096`, `mmap_size=0`, defensive `-wal`/`-shm` cleanup on backup snapshots.
- `tv_crypto.c`: OpenSSL `EVP_aes_256_gcm` (`TV02` + HKDF-SHA256 + AAD + checked `RAND_bytes` + `OPENSSL_cleanse` + `CRYPTO_memcmp`) and streaming `EVP_Digest*` SHA-256.
- `tv_zstd.c`: streaming `libzstd` decompression with strict output cap and EOF check.
- `tv_posix.c`: `openat` + `O_NOFOLLOW` + `O_EXCL` `0600` atomic `fsync`ed writes, `0700` dirs, `flock`, `lstat`/`fstat`, `realpath`, stop signals.

## 30-second path

```bash
# macOS: brew install openssl zstd  (libsqlite3 comes from macOS SDK)
# Ubuntu: sudo apt-get install clang libsqlite3-dev libssl-dev libzstd-dev
git clone https://github.com/joe-broadhead/trace-vault.git && cd trace-vault
make ci

./tv/trace-vault banner
export TRACE_VAULT_DIR=~/.trace-vault
./tv/trace-vault init
./tv/trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
./tv/trace-vault search "migration"
./tv/trace-vault verify
./tv/trace-vault encrypt-key --migrate    # optional: in-place TV02 migration
```

## Measured performance

Apple Silicon (macOS arm64), **Tier M** (`92` files, `2.76 MiB`), **5 interleaved A/B repeats**, parity-gated (`bench/compare.py --tier M --repeats 5 --mode both`), Blood `0.0.25` (`--release --opt z --lto full --strip-blame`) vs Rust `1.0.0`:

| Workload | Rust `1.0.0` (wall \| RSS) | Blood `0.0.25` (wall \| RSS) | Wall Speedup |
|---|---:|---:|---:|
| Binary size | `5.44 MiB` (`5,708,704 B`) | **`0.65 MiB`** (`676,440 B`) | **`8.44×` smaller** |
| `version` | `18.29 ms \| 6.91 MiB` | **`14.95 ms \| 1.92 MiB`** | **`1.22×`** |
| `init` | `26.89 ms \| 9.73 MiB` | **`26.02 ms \| 5.66 MiB`** | **`1.03×`** |
| `ingest_full` | `1,449.79 ms \| 20.73 MiB` | **`597.13 ms \| 33.22 MiB`** | **`2.43×`** |
| `ingest_noop` | `676.07 ms \| 20.47 MiB` | **`32.91 ms \| 5.33 MiB`** | **`20.54×`** |
| `rebuild` | `667.80 ms \| 19.62 MiB` | **`250.32 ms \| 35.30 MiB`** | **`2.67×`** |
| `search` | `29.21 ms \| 11.41 MiB` | **`22.27 ms \| 3.59 MiB`** | **`1.31×`** |
| `sessions` | `27.78 ms \| 11.34 MiB` | **`16.41 ms \| 3.88 MiB`** | **`1.69×`** |
| `lineage` | `28.31 ms \| 11.55 MiB` | **`18.12 ms \| 2.80 MiB`** | **`1.56×`** |
| `usage` | `29.95 ms \| 12.00 MiB` | **`15.09 ms \| 3.72 MiB`** | **`1.98×`** |
| `context_pack` | `28.75 ms \| 14.09 MiB` | **`17.91 ms \| 5.16 MiB`** | **`1.61×`** |
| `verify` (10 invariants) | `245.05 ms \| 67.73 MiB` | **`137.26 ms \| 11.23 MiB`** | **`1.79×`** (`6.03×` less RSS) |
| `export --include-raw` | `82.09 ms \| 50.17 MiB` | `101.31 ms \| 30.20 MiB` | `0.81×` (`1.66×` less RSS) |
| `backup` (DB + blobs + manifest) | `300.36 ms \| 64.78 MiB` | **`89.24 ms \| 49.81 MiB`** | **`3.37×`** |

- **Tests:** `25/25` native, `25/25` `--asan`, `25/25` `--ubsan`, `12/12` adapter conformance.

## CLI cheatsheet

```bash
trace-vault banner
trace-vault --version
trace-vault init | status | doctor | config
trace-vault discover | ingest | sync [--enrolled] | watch
trace-vault enroll [--commit] [--exclude-root DIR] [--print-service | --install-service]
trace-vault verify [--strict] [--fast] | rebuild [--allow-plaintext-fts]
trace-vault search <QUERY> | sessions | session <ID> | lineage <ID> | usage
trace-vault context-pack --session <ID> | --native-session <P:ID> | --logical-session <ID>
trace-vault encrypt-key [--migrate [--allow-plaintext-fts]]
trace-vault export --out <FILE> [--include-raw | --ndjson-events]
trace-vault backup --out <DIR> | restore --from <DIR> --to <DIR>
trace-vault delete --source-id <ID> | --raw-record-id <ID>
trace-vault gc | retention | tombstones | support-bundle | completions <shell>
```

## Documentation

| Topic | Link |
|---|---|
| Quickstart | [docs/user/QUICKSTART.md](docs/user/QUICKSTART.md) |
| Context Packs (`v1`) | [docs/user/CONTEXT_PACK.md](docs/user/CONTEXT_PACK.md) |
| Provider support matrix | [docs/providers/SUPPORT_MATRIX.md](docs/providers/SUPPORT_MATRIX.md) |
| Architecture layers | [docs/architecture/LAYERS.md](docs/architecture/LAYERS.md) |
| Testing & invariants | [docs/architecture/TESTING.md](docs/architecture/TESTING.md) |
| Disaster recovery | [docs/runbooks/DISASTER_RECOVERY.md](docs/runbooks/DISASTER_RECOVERY.md) |
| Security & threat model | [SECURITY.md](SECURITY.md) · [docs/security/THREAT_MODEL.md](docs/security/THREAT_MODEL.md) |
| Release status & gates | [docs/release/STATUS.md](docs/release/STATUS.md) · [docs/release/RC_GATE.md](docs/release/RC_GATE.md) |
| Changelog | [CHANGELOG.md](CHANGELOG.md) |

Site: **https://joe-broadhead.github.io/trace-vault/**

## Build, test & benchmark

```bash
export PATH="$HOME/.blood/bin:$PATH"
make ci

# Blood-only benchmark (or add --rust /path/to/rust-trace-vault --mode both)
python3 bench/compare.py --tier M --repeats 5 --blood-only
```

## Notes & historical archive

- **Not a sole archive:** keep native coding-agent stores alongside your vault.
- Historical Rust `1.0.0` source is preserved on branch `rust-archive` (tag `rust-archive-9431342`).
- Dual-licensed under **[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)**. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
