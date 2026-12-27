<!--
  Release notes for the Blood 0.0.25 edition of trace-vault (procedure:
  docs/development/release.md, docs/release/RC_GATE.md). Visibility and public
  release authorization remain strictly human decisions. Historical Rust 1.0.0
  source and release evidence are preserved on branch `rust-archive`
  (tag `rust-archive-9431342`).
-->

## trace-vault — Blood `0.0.25` edition

Point `trace-vault` at your agent home directories and get a private, **read-only**
SQLite vault over the records they hold: exact provenance, linear-time secret
redaction, optional `TV02` AES-256-GCM full encryption, rebuildable FTS5 search
and lineage, 10-invariant verification, and trustworthy export / backup / deletion.

**Not a system of record and not a sole archive.** Keep native provider stores
(see [`docs/release/V1_SOLE_ARCHIVE_DECISION.md`](docs/release/V1_SOLE_ARCHIVE_DECISION.md)).
Verification is strong but not a complete zero-drop certificate on multi-GB vaults.
There is no daemon, no `.Net` capability, no network symbols, and no telemetry.

### Highlights

- **Pure Blood `0.0.25` + thin `< 1,000`-LOC C shim.** Application logic lives under `tv/` with no `deps` field in `tv/package.blood` (zero third-party Blood package dependencies); `tv/c/` (`tv_abi.h`, `tv_sqlite.c`, `tv_crypto.c`, `tv_zstd.c`, `tv_posix.c`) wraps only `libsqlite3` (+ FTS5), OpenSSL `libcrypto`, `libzstd`, and POSIX syscalls under strict `-Werror` and CI `ASan + UBSan`.
- **Zero network, CI-sealed.** Built with `make build` (`--release --opt z --lto full --strip-blame`) → `./tv/trace-vault`; `make seal` verifies zero network symbols via `nm -u`.
- **Read-only collection & zero silent drops.** Native SQLite stores open via `file:...?mode=ro` with `SQLITE_DBCONFIG_DEFENSIVE=1` and `trusted_schema=OFF`. Every observed record lands in an explicit state (`complete` / `partial` / `unknown` / `excluded` / `quarantined` / `failed`), and failed batches never advance cursors.
- **`TV02` full encryption at rest.** OpenSSL `EVP` HKDF-SHA256 + AAD-bound `aes-256-gcm-v2` via `encrypt-key` (or `encrypt-key --migrate` on existing vaults). When encrypted (`encryption_scope = "full"`), `raw_records.native_json` is `NULL`, event payloads live in `TV02` blobs, and `search_docs`/`search_fts`/`turns.summary` stay empty unless `--allow-plaintext-fts` is explicitly passed to `rebuild`.
- **CLI & operations.** `banner`, strict typed flag parsing (exit `2` on unknown/wrong-subcommand flags), `enroll` with `--provider-interval` throttling (`enrollment-attempts.json`) and optional `launchd`/`systemd` service generation, signal-aware streaming `watch`, manifest-verified `backup`/`restore`, transitive handoff-cascade + dual-provenance `delete`, and `context-pack.v1`.
- **Providers.** 13 registered adapters in `tv/adapters.blood` (11 providers plus `reference` and `reference-sqlite`, with aliases `claude` → `claude-code` and `opencode2` → `opencode`). Pi, Claude Code, Grok, and OpenCode are **GA**; Codex, Hermes, OpenClaw, Goose, Prime, Pi Durable, and dsh are **Supported**.

### Historical Rust `1.0.0`

The prior Rust `1.0.0` implementation, Cargo dependency tree, and historical release evidence are preserved on branch `rust-archive` (tag `rust-archive-9431342`).

### Documentation

- Site: <https://joe-broadhead.github.io/trace-vault/>
- Quickstart: [`docs/user/QUICKSTART.md`](docs/user/QUICKSTART.md)
- Support matrix: [`docs/providers/SUPPORT_MATRIX.md`](docs/providers/SUPPORT_MATRIX.md)
- Data model: [`docs/architecture/DATA_MODEL.md`](docs/architecture/DATA_MODEL.md)
- Security / threat model: [`docs/security/THREAT_MODEL.md`](docs/security/THREAT_MODEL.md)
- Release status & gates: [`docs/release/STATUS.md`](docs/release/STATUS.md), [`docs/release/RC_GATE.md`](docs/release/RC_GATE.md)

### License

Dual-licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT).
