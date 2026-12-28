# AGENTS.md

`trace-vault` is a **private, read-only evidence vault for agent work traces**, implemented in **real Blood `0.0.25`** (`tv/`) over a **strictly `< 1,000`-line thin C shim** (`tv/c/`) wrapping `libsqlite3` + FTS5, OpenSSL `libcrypto`, `libzstd`, and POSIX syscalls. Historical Rust `1.0.0` source is preserved on branch `rust-archive` (tag `rust-archive-9431342`).

## Layout
- `workspace.blood` — Blood `0.0.25` workspace (`toolchain: "0.0.25"`)
- `tv/` — Blood `0.0.25` modules:
  - `package.blood` — Manifest (`caps: [.Env, .Stdio, .Process]`, `test_caps: [.Env, .Stdio, .Process]`, no `.Net`, strict `-Werror` `c_flags`)
  - `native.blood` — `extern service TvSys` declarations
  - `main.blood` — Direct `std.os.args()` entrypoint with `SIGPIPE` handling
  - `cli.blood` — Strict typed subcommand parser including `banner` (rejects unknown/wrong-subcommand flags with exit `2`)
  - `domain.blood` — Closed `TvError`, streaming SHA-256 `id_from_parts`, RFC 8259 canonical JSON, RFC 3339 civil calendar timestamps, handoff marker parser
  - `redact.blood` — Linear-time multi-stage secret redactor (JSON/escaped JSON/nested objects/YAML/multiline/dotenv/PEM/URL userinfo/Authorization/modern AI & cloud prefixes)
  - `store.blood` — Schema V1–V5, checked SQLite transactions, `TV02` AAD-bound HKDF AES-256-GCM, raw-32B-safe key loader, relative `blobs/<hh>/<sha256>`, `init`/`config`/`status`/`doctor`/`gc`/`retention`/`tombstones`/`encrypt-key` (`--migrate`)
  - `ops.blood` — Atomic single-txn `rebuild`, 10-invariant `verify`, transitive dual-provenance `delete`, manifest-verified bundle `backup`/`restore`, `export`, `support-bundle`, `search`, `sessions`, `session`, `lineage`, `repositories`, `files`, `usage`, `context-pack.v1`
  - `adapters.blood` — All 13 registered adapters (11 providers + `reference`/`reference-sqlite`) + aliases (`claude`→`claude-code`, `opencode2`→`opencode`), OpenCode v1+v2, Goose `toolRequest`/`toolResponse`, OpenClaw `subagent_runs`, Pi-Durable `parent.conversationId`, universal tool pairing, real SQLite HWM cursors, honest `conformance`
  - `ingest.blood` — Confined discovery (`realpath` + `--exclude-root`), bounded `TV_MAX_RECORD_BYTES` `pread` reader, mid-file rewrite detection, atomic batch+cursor commit, `enroll` (`--provider-interval` throttling via `enrollment-attempts.json` and optional `launchd`/`systemd` service generation), `sync --enrolled`, signal-aware streaming `watch`
  - `tests.blood` — Adversarial invariant tests (`TV-01`..`TV-25`)
- `tv/c/` — Thin C shim (`< 1,000` LOC, CI-gated, `-Werror`):
  - `tv_abi.h`, `tv_sqlite.c`, `tv_crypto.c`, `tv_zstd.c`, `tv_posix.c`
- `fixtures/providers/` — 11 synthetic provider fixture directories (12 suites including reference/SQLite conformance; `openclaw` ships both JSONL and SQLite fixtures)
- `bench/compare.py` — Parity-gated interleaved benchmark harness (`--blood-only` or `--rust <bin>`)
- `docs/` — MkDocs site source

## Commands
- `make check` — C LOC `< 1,000` gate + strict `clang -Werror` + `blood check --all-errors`
- `make test` — `TRACE_VAULT_FIXTURES_DIR=$PWD/fixtures/providers blood test --timeout 180 --all-errors`
- `make sanitize` — `blood test --dev --asan` and `blood test --dev --ubsan`
- `make build` — `blood build --release --opt z --lto full --strip-blame tv.main -o tv/trace-vault`
- `make ci` — Full local gate (`check`, `test`, `sanitize`, `seal`, `conformance`, `smoke`)

## Non-Negotiable Invariants
- Read-only toward native agent stores (`file:...?mode=ro` snapshots with `SQLITE_DBCONFIG_DEFENSIVE=1` and `trusted_schema=OFF`).
- Zero silent drops (`complete` / `partial` / `unknown` / `excluded` / `quarantined` / `failed`), cursor never advances on failed batch.
- Owner-only `0o700`/`0o600` modes, `O_NOFOLLOW`/`O_EXCL` atomic `fsync`ed writes, fail-closed `TV02` (`aes-256-gcm-v2`, `encryption_scope = "full"`) encryption eliminating plaintext payloads and FTS (`native_json=NULL`, encrypted event blobs, empty `search_docs`/`search_fts`/`turns.summary` unless `--allow-plaintext-fts`), while operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite.
- Zero `.Net` capability and zero network symbols in binary (`make seal`).
