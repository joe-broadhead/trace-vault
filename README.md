# trace-vault

<div align="center">

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-yellow.svg)](LICENSE-MIT)
[![Blood](https://img.shields.io/badge/Blood-0.0.25-9E1B32.svg)](https://github.com/anomalyco/blood)
[![C shim](https://img.shields.io/badge/C%20shim-932%20LOC%20(%3C1k)-555555.svg)](tv/c)
[![Binary](https://img.shields.io/badge/binary-677%20KiB-0E8A16.svg)](#measured-performance)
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
Built in **Blood `0.0.25`** · **zero** third-party Blood deps · **932-line** `-Werror` C11 shim · **zero** network symbols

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
| **Tiny Blood binary** | **`693,496 B` (`677 KiB` / `0.66 MiB`)** release (`--opt z --lto full --strip-blame`, macOS arm64) — **`8.23×` smaller** than Rust `1.0.0` (`5.44 MiB`) |
| **Zero Blood deps** | No `deps` field in `tv/package.blood` (zero third-party Blood package dependencies); `caps`/`test_caps: [.Env, .Stdio, .Process]` (**zero `.Net` capability** and **zero network symbols**, CI-gated by `scripts/check_seal.sh`) |
| **Audited thin C shim** | **`932` LOC** (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`), CI-gated `< 1,000` LOC, zero `-Werror` warnings |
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

Thin C shim (`tv/c/`, `932` LOC total):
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
| Binary size | `5.44 MiB` (`5,708,704 B`) | **`0.66 MiB`** (`693,496 B`) | **`8.23×` smaller** |
| `version` | `16.42 ms \| 6.92 MiB` | **`15.02 ms \| 1.92 MiB`** | **`1.09×`** (`3.60×` less RSS) |
| `init` *(1-shot)* | `20.25 ms \| 9.77 MiB` | `37.12 ms \| 5.70 MiB` | `0.55×` (`79.0M` vs `78.2M` instr) |
| `ingest_full` *(1-shot)* | `1,440.58 ms \| 20.78 MiB` | **`572.44 ms \| 30.95 MiB`** | **`2.52×`** |
| `ingest_noop` | `661.07 ms \| 20.50 MiB` | **`32.28 ms \| 5.44 MiB`** | **`20.48×`** (`3.77×` less RSS) |
| `rebuild` | `630.99 ms \| 19.66 MiB` | **`227.78 ms \| 33.34 MiB`** | **`2.77×`** |
| `search` | `30.65 ms \| 11.41 MiB` | **`24.89 ms \| 3.67 MiB`** | **`1.23×`** (`3.11×` less RSS) |
| `sessions` | `28.20 ms \| 11.34 MiB` | **`18.99 ms \| 3.91 MiB`** | **`1.48×`** (`2.90×` less RSS) |
| `lineage` | `28.56 ms \| 11.53 MiB` | **`17.40 ms \| 2.80 MiB`** | **`1.64×`** (`4.12×` less RSS) |
| `usage` | `31.56 ms \| 11.97 MiB` | **`17.76 ms \| 3.80 MiB`** | **`1.78×`** (`3.15×` less RSS) |
| `context_pack` | `31.39 ms \| 14.05 MiB` | **`19.43 ms \| 5.22 MiB`** | **`1.62×`** (`2.69×` less RSS) |
| `verify` (10 invariants) | `248.40 ms \| 67.72 MiB` | **`142.13 ms \| 12.55 MiB`** | **`1.75×`** (`5.40×` less RSS) |
| `export --include-raw` | `74.26 ms \| 50.22 MiB` | **`71.15 ms \| 15.72 MiB`** | **`1.04×`** (`3.19×` less RSS) |
| `backup` (DB + blobs + manifest) | `321.55 ms \| 64.77 MiB` | **`89.70 ms \| 49.78 MiB`** | **`3.58×`** (`1.30×` less RSS) |

- **Wins:** **`12/12` repeated workloads** faster in wall time (and **`12/13` total** including single-shot `init`).
- **Tests:** `29/29` native, `29/29` `--asan`, `29/29` `--ubsan`, `29/29` `--tsan` (including 3 seeded property tests), `12/12` adapter conformance.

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
