# Changelog

All notable changes to this project are documented in this file.

## [Unreleased]

### Added
- **Rebuilt `trace-vault` in pure Blood `0.0.25` (`workspace.blood`, `tv/`)** with no `deps` field in `tv/package.blood` (zero third-party Blood package dependencies) and a strictly `< 1,000`-line thin C shim under `tv/c/` (`tv_abi.h`, `tv_sqlite.c`, `tv_crypto.c`, `tv_zstd.c`, `tv_posix.c`) wrapping only `libsqlite3` (+ FTS5), OpenSSL `libcrypto`, `libzstd`, and POSIX syscalls.
- **Strict binary seal & CI gates (`.github/workflows/ci.yml`, `Makefile`):** `blood (ubuntu-latest)` and `blood (macos-latest)` verify pinned Blood `0.0.25` installer SHA-256, `< 1,000` C shim LOC, strict `clang -Werror`, `blood check --all-errors`, native tests (`tv/tests.blood`, `TV-01`..`TV-25`), `ASan + UBSan`, `--release --opt z --lto full --strip-blame` build (`./tv/trace-vault`), zero `.Net` capability and zero network symbols (`make seal`), adapter conformance, and CLI smoke tests. `docs & hygiene` runs `scripts/check_action_pins.sh`, `scripts/version_check.sh`, and `mkdocs build --strict`.
- **Full `TV02` (`aes-256-gcm-v2`) encryption at rest** using OpenSSL `EVP` (`EVP_aes_256_gcm`, `HKDF-SHA256`, `RAND_bytes`, `OPENSSL_cleanse`, `CRYPTO_memcmp`) with mandatory AAD binding (`TV02|<vault_id>|<obj_id>|<content_hash_hex>|aes-256-gcm-v2`), `encryption_scope = "full"` (`raw_records.native_json = NULL`, encrypted event blobs, empty FTS/summary tables unless `rebuild --allow-plaintext-fts`), raw-32-byte-safe key loading, and `encrypt-key --migrate` for migrating existing unencrypted vaults.
- **Hardened CLI & durability:** `banner`, strict typed flag parsing (rejecting unknown and wrong-subcommand flags with exit `2`), `enroll` with `--provider-interval` throttling (`enrollment-attempts.json`) and optional `launchd`/`systemd` service generation, atomic single-transaction `rebuild`, 10-invariant `verify`, transitive handoff-cascade + dual-provenance `delete` (outbox unlinks via `openat`+`unlinkat`, FTS5 `optimize`, `VACUUM`, `wal_checkpoint(TRUNCATE)`), manifest-verified bundle `backup`/`restore`, relative `blobs/<hh>/<sha256>` paths, linear-time multi-stage secret redaction (`tv/redact.blood`), bounded `TV_MAX_RECORD_BYTES` `pread` reader with mid-file rewrite detection, and `file:...?mode=ro` snapshots with `SQLITE_DBCONFIG_DEFENSIVE=1` and `trusted_schema=OFF`.
- **Parity-gated benchmark harness** (`bench/compare.py`) supporting `--blood-only` and `--rust <bin>` comparisons.

### Changed
- Consolidated release docs around `docs/release/STATUS.md`, `docs/release/RC_GATE.md`, `docs/release/PLATFORM_MATRIX.md`, `docs/release/SOAK.md`, `docs/release/BRANCH_PROTECTION.md`, and `docs/release/V1_SOLE_ARCHIVE_DECISION.md`.
- Updated `SECURITY.md`, `THIRD_PARTY_NOTICES.md`, `CONTRIBUTING.md`, `AGENTS.md`, `RELEASE_NOTES.md`, `.github/PULL_REQUEST_TEMPLATE.md`, and `docs/` for the Blood `0.0.25` toolchain and `./tv/trace-vault` CLI.
- All 13 adapters (`claude-code`, `codex`, `dsh`, `goose`, `grok`, `hermes`, `openclaw`, `opencode`, `pi`, `pi-durable`, `prime`, `reference`, `reference-sqlite`, plus aliases `claude` → `claude-code` and `opencode2` → `opencode`) live in `tv/adapters.blood`.

### Removed
- Removed obsolete Rust `1.0.0` release/audit evidence files and stale `bench/compare-{L,M}.json` snapshots from `master`. The complete historical Rust `1.0.0` codebase, Cargo dependency tree, and release evidence are preserved on branch `rust-archive` (tag `rust-archive-9431342`).

## Historical Rust Releases (archived on `rust-archive`, tag `rust-archive-9431342`)

The entries below document the archived Rust `1.0.0` and pre-1.0 releases preserved on branch `rust-archive` (tag `rust-archive-9431342`).

### Pre-cutover Rust `[Unreleased]` highlights (archived)

### Fixed
- `enroll --commit` writes `enrollment.json` with `bootstrap: in_progress` before the first pass and installs the supervisor first, so a killed pass can resume through `sync --enrolled`. `bootstrap` becomes `complete` only after a pass exits 0. A file that omits the field is complete. A second commit of the same roots continues from the cursors.
- An unchanged SQLite source is not snapshotted again after a clean pass stored `#sq:1` and the file fingerprint, including the `-wal` sidecar, still matches. A cursor that is not settled, a WAL change, and `--force-rescan` still snapshot. The skip does not open the live database.
- A committed batch updates the status count cache inside the same transaction. An interrupted pass no longer drops that cache and forces eight `COUNT(*)` scans. `status` also reports each provider's newest cursor time. `TRACE_VAULT_STATUS_EXACT=1` still recounts.
- Discovery keeps Grok, Prime, and Pi Durable when their store path ends in `/sessions`. A dsh bot home is still a dsh tree on a dsh pass. A pass that skips every file it sees exits 2 and records included, skipped, and rejected counts. A provider directory with no files still exits 0.
- dsh message text is read from `data.message.content`.
- A Goose session stores its name as the native id. A later message does not replace that name with the sqlite id.
- Pi Durable conversation reads follow the cursor and a row limit. The earliest conversation is still loaded so the file stem stays the root native id.
- `context-pack --refresh` forces each origin only onto that provider's own stores. Roots the vault already tracks stay unforced. `--refresh-root` stays the whole set and is not forced.
- `watch --once` exits 2 when the ingest pass records errors. A quiet pass prints those errors on stderr.
- Shell completions include `enroll`, `enrollment`, and `unenroll`.
- `sessions` text output includes each session's `source_path`.
- `export --ndjson-events` redacts event payloads unless `--include-raw` is set, and creates `events.ndjson` owner-only.
- Search redaction runs before the 8000-byte index cap and treats `secret_key` and hyphenated secret keys as secrets.
- Discovered walk roots, conventional enroll directories, and harness-relay bot store directories that canonicalize to `$HOME` or `/` are refused, including a dsh `home` of `/`.
- The published MkDocs site omits private dogfood counts and the ship-track status page. `docs.yml` already deploys that site on every push to `master`.
- A blob delete whose path cannot be canonicalized is not unlinked.
- OpenClaw JSONL messages keep the session id established earlier in the same file.
- `HARNESS_RELAY_BOTS_DIR`, a leading `~/` on `assistant_root`, and `HERMES_HOME` are honored when set. An OpenClaw refresh root keeps the `openclaw` provider even when the path does not contain that word.

### Added
- `enroll --provider-interval provider=seconds` (repeatable, minimum 15). The launchd or systemd unit still uses `--interval-secs`. `sync --enrolled` skips a listed provider until its own interval has elapsed, without opening the vault for that skip. An in-progress bootstrap ignores the map so a killed pass still resumes.
- CI and the release-candidate workflow set a concurrency group. A newer pull request run cancels the older one. A push to `master` and a release-candidate run are not cancelled.
- `claude` is an alias of `claude-code` at the registry and on
  `context-pack --native-session`. `claude:latest` reads sessions stored as
  `claude-code`. The manifest still has one Claude Code row. `opencode2`
  resolves to `opencode` the same way. Existing rows are not rewritten.
- `context-pack --refresh` for OpenClaw also ingests each harness-relay bot
  state directory. A profile in `~/.harness-relay/bots/*.toml` contributes
  `<assistant_root>/.openclaw` and an absolute `[openclaw] state_dir` when
  that directory exists. The desktop `~/.openclaw` root is unchanged.
  Retired profile directories are not scanned.
- Supported adapters for Goose (`goose`), Prime (`prime`), Pi Durable
  (`pi-durable`), and dsh (`dsh`). Each has a synthetic fixture, a discovery
  rule, and a `context-pack --refresh` root. Goose reads `sessions` and
  `messages` only, names tools from `toolCall.value.name`, and keeps session
  metadata across later messages. Prime treats `parentId` as an event parent
  and reads tool status from `message.details.status`. Pi Durable accepts
  numeric conversation ids, uses the source file stem as the root native id,
  and treats `parent.conversationId` as a branch (`owner` is not a subagent).
  dsh reads the highest canonical generation, including concatenated checksummed
  `.jsonl.zstd` frames, and uses the session header `id` when that line is
  present. `.zst` and gzip stay skipped. `generic` stays unwired: an argv
  template has no store. These four are Supported, not the frozen GA class.
- `context-pack --refresh` for OpenCode also ingests each harness-relay bot
  store. A profile in `~/.harness-relay/bots/*.toml` contributes
  `<assistant_root>/.home/.local/share/opencode` and
  `<assistant_root>/.local/share/opencode` when that directory exists. The
  desktop store is unchanged. Retired profile directories are not scanned.
  Operator view: `docs/providers/HARNESS_PARITY.md`.
- `trace-vault sync`: incrementally re-ingest the roots this vault already tracks
  (from its installations), so a vault stays fresh without a daemon and without
  walking a store the user never opted into. `sync --root <dir>` bootstraps.
- `context-pack --refresh`: ingest the **origin providers'** default stores (plus
  anything already tracked) immediately before building a pack, so handoff is
  always fresh in one call. A `pi` origin ingests `~/.pi` when that directory
  exists, plus roots this vault already tracks. It does not discover an
  unrelated home.
- `known_roots` and provider-root discovery (now in `tv/ingest.blood`).
- `trace-vault watch`: a foreground polling loop that incrementally re-ingests
  the roots the vault tracks (default every 5s; `--once` for a single pass). It
  is not a daemon — Ctrl-C stops it — consistent with the on-demand design.
- `context-pack --native-session <provider>:latest` resolves the newest ingested
  session for a provider (after any `--refresh`), so a caller need not know the
  id.
- `sessions` now reports each session's `source_path` and orders by real event
  time (newest first), so a caller can match a session to a working directory.
- A refresh skips the derived rebuild when nothing new was ingested, keeping a
  no-op `--refresh` fast.
- Grok's default root is narrowed to `~/.grok/sessions`; a live `~/.grok` can
  hold tens of GB of unrelated caches.
- Cross-harness handoff lineage: the in-band `[trace-vault:handoff …]` marker
  ingests as a canonical `handoff` edge plus a session `logical_session_id`.
  `verify` reports an un-ingested origin as incompleteness and a handoff cycle as
  a hard failure; provenance deletion cascades to descendant seed records so
  `rebuild` cannot resurrect embedded origin content.
- `context-pack` command and `Vault::build_context_pack`: a bounded, deterministic,
  provenance-exact Context Pack for cross-harness session handoff (harness-relay
  consumes it to seed a new native segment). Contract:
  `docs/contracts/context-pack.v1.schema.json`; see `docs/user/CONTEXT_PACK.md`.

### Fixed
- OpenClaw SQLite replay and `subagent_runs` rows record a leading
  `[trace-vault:handoff …]` marker, the same way the other SQLite adapters do.
- Backup sqlite, its manifest, copied blobs, export files, and
  `context-pack --out` are owner-read/write (`0600`; blob directories `0700`).
- `provider:latest` is the newest ingested session for that provider. It is
  not the first match inside a global list of 1000 sessions.
- OpenClaw `subagent_runs` are their own sessions. The run id is the native
  session id and `parent_session_id` is the parent session.
- Claude Code and OpenCode no longer advertise `supports_subagents`. Claude
  Code stores `parentUuid` as an event parent. OpenCode stores `parent_id` as
  a session parent. SQLite inventory quotes table names taken from
  `sqlite_master`.
- Quickstart names the living classes GA and Supported. The support-matrix
  definition names the frozen GA four (Pi, Claude Code, Grok, OpenCode) and
  keeps the 2026-10-15 dogfood stamps on Pi and Grok only. `sync` / `watch`
  help and `context-pack --refresh` help describe tracked roots and origin
  stores. Shell completions list `sync` and `watch`. The README cheatsheet
  uses `export --out` and `restore --from` / `--to`. Pi records `parentId` as
  `parent_event_id`, and a Pi tool result is `message.role` `toolResult`.
  Claude Code emits tool rows from the adapter.
- Capability flags now match the rows each adapter emits. Codex does not claim
  branches. Grok does not claim subagents. Hermes does not claim subagents or
  tool pairing. OpenClaw does not claim tool pairing. Hermes still records
  `parent_session_id` as the session parent, and OpenClaw still emits
  `subagent_runs`.
- The archived Rust release-candidate workflow triggered on `v*` (it still matched only the retired
  `v0.1.0` line, so no current tag could fire it).
- `verify`'s `sqlite_hwm` "no raw rowids retained" diagnostic was unreachable
  (shadowed by the preceding `mx < h` branch); it now reports the specific note.
- `installations.roots_json` now records the **union** of every ingest's roots.
  The installation id is a stable per-vault UUID, so the row is inserted once and
  the roots were previously frozen at the first `ingest` — a `--root` ingested
  later was silently missing from `sync`/`known_roots`.
- A no-op refresh still rebuilds derived projections when the vault has never
  derived (`Vault::has_derivation`), so a pack can never be empty for that reason.
- `sessions` orders by a covering index (`events(session_id, occurred_at)`, added
  in `MIGRATION_V5`) instead of scanning every event of every session.

### Changed
- Codex, Hermes, and OpenClaw move from the retired Experimental provider class
  to **Supported**. Pi, Claude Code, Grok, and OpenCode stay **GA**. The
  2026-10-15 dogfood stamps (Pi 1.0.2, Grok 1.0.52) do not move. Parser bumps
  from the 2026-10-20 schema check: Pi 0.2.1, Codex 0.2.2, Grok 0.2.1, OpenCode
  0.2.1, Hermes 0.2.1. OpenClaw stays 0.2.0 because no live store was present.
  Claude Code stays 0.2.0.
- A later session upsert patches metadata onto the row already stored.
  An empty object does not wipe `session_type` or a handoff logical id.
  `parent_session_id` still uses the previous parent when the new row has none.
- Schema `user_version` 4 → 5 (`MIGRATION_V5` adds an index only; no data
  migration). Opening a v5 vault with an older binary fails closed, as designed.
- `context-pack --refresh` now **ingests only** (no global derived rebuild): a
  Context Pack's turns, tools, and now file effects all come from canonical
  events, so a handoff refresh is incremental. A no-op refresh on a
  25k-record vault went from ~17s to ~0.01s.
- A no-op JSONL ingest reuses the stored boundary digest instead of re-reading
  the entire consumed prefix; the digest runs only when a file's fingerprint
  changed.

### Removed
- Dead code found by the second dead-material audit: `DomainError::Compatibility`,
  `JsonlError::InvalidUtf8`, `HWM_FULL_SAMPLE_MAX`, `ContextPack::estimate_tokens`,
  `Vault`'s unused `OpenOptions`, the archived adapters duplicate `str_field`, a no-op
  `let _ = &mut env;` binding, and the no-op `--force-dev-insecure` flag. The
  unused `uuid` serialization feature was dropped too (no serialized type contains a `Uuid`).
- **StarTrace provider support** (adapter, discovery rules, conformance suite, fixtures,
  and the StarTrace-specific per-session sequence/meta checks in `verify`). Current
  provider set is Pi, Claude Code, Grok, OpenCode, Codex, Hermes, OpenClaw,
  Goose, Prime, Pi Durable, and dsh. Historical release/audit docs that mention
  StarTrace are left as written.
- Unused `Vault::has_active_tombstone` and `Vault::lift_tombstone`. The live
  tombstone check and the `force_rescan` lift stay. Also unused:
  `CanonicalEntity::Occurrence` (the occurrences table is still filled from
  each event), `RunState::{Pending,Canceled}`, `SourceKind::{Directory,Archive,Other}`,
  `BlobError::{Sqlite,Integrity,Missing}`, and the crate-root re-exports of
  `encrypt_blob` and `decrypt_blob`. Three tests whose assertions were already
  made by a stronger test were removed. `crash_boundary_batch_idempotent` stays
  because the v1 claim matrix names it.

## [1.0.0] — 2026-08-02 (historical Rust, tag `rust-archive-9431342`)

### Added
- Public **v1.0.0** ship track (Linear S0–S3): claim freeze, GA vs experimental provider matrix, sole-archive refusal
- StarTrace `journal-upstream-pin.sqlite3` with filled PROVENANCE (upstream binary/API capture)
- Release evidence for soak ship gate, backup→restore drill, integrity residual dispositions

### Changed
- Package version `1.0.0`; docs/STATUS/RC_GATE/CLAIM_MATRIX reframed from `0.1.0-alpha` RC language
- Honest support classes: Pi / Claude Code / Grok / OpenCode **GA**; Codex / Hermes / OpenClaw / StarTrace **Experimental**

### Notes
- Not a sole archive. Calendar soak ≥500/21d remains the sole-archive upgrade bar.
- Usage/cost extraction remains provisional (not invoice-grade).

## [0.1.0-alpha.4] — 2026-07-30

### Fixed (re-audit remediation)
- StarTrace hash domain → `startrace.session.event.v1`; schema `created_ts_ms`/`has_plan`; chain+seq continuity; exact payload BLOB; session raw rows
- SQLite empty-batch **cursor-only stage commits** (OpenCode/Hermes multi-table)
- Stable vault `install_uuid` (not root-order identity)
- Encryption **fail-closed** without key; `get_blob_secure` decrypt path
- Deletion provenance-only (no global content-hash tombstones)
- Verify fails on blob/tool/edge orphans; decode failures count
- Docs demoted from overclaiming eight-provider production support

## [0.1.0-alpha.3] — 2026-07-30

### Added
- Process-kill harness (`scripts/fault-kill-harness.sh`) and inject-fault env gates
- Atomic restore staging with verify-before-adopt
- Dual-build compare + fixture accounting scripts
- CI Actions pinned by full commit SHA; reproducible build comparison + kill harness jobs (historical Rust CI, `rust-archive-9431342`)

## [0.1.0-alpha.2] — 2026-07-30

### Fixed (external audit remediation)
- Ingest cursor no longer advances past a failed batch (silent-loss path)
- StarTrace adapter rewritten for binary schema + domain-separated hash + per-session cursor
- Deletion redacts vault content and blocks FTS resurrection after rebuild
- Expanded `verify` (integrity_check, raw/blob checks, tombstone search leaks)
- Installation-scoped session IDs; tool call/result merge; auto-occurrences
- Version/docs demoted from false RC to **alpha**; release gates reopened

### Notes
- Repository remains **private**. Not public-release-ready.
- Dual license Apache-2.0 OR MIT.

## [0.1.0-rc.1] — 2026-07-30 (superseded / rejected)

Prior candidate rejected by audit; kept for history only.

