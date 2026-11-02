# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html), with pre-releases
named `-alpha.N`, `-beta.N` and `-rc.N`.

## [Unreleased]

Changes since `v1.0.0-beta.1`. Items marked **BREAKING** change behaviour that
scripts, packagers or library users may rely on; see [Upgrading](#upgrading).

### Added

- **Enrollment.** `enroll` previews the agent session directories found on
  this machine; `enroll --commit` writes `enrollment.json`, ingests them, and
  installs a per-user launchd agent or systemd timer that runs
  `sync --enrolled` every 60 seconds and exits. Options: `--provider`,
  `--root`, `--exclude-root`, `--include-bots`, `--interval-secs`,
  `--provider-interval provider=seconds`, `--no-supervisor`, `--dry-run`.
  `enrollment` prints the policy and the roots it resolves to; `unenroll`
  removes the job and the policy and keeps the vault. `sync --enrolled` runs
  an enrolled pass.
- **Providers.** Adapters for Goose (`goose`), Prime (`prime`), Pi Durable
  (`pi-durable`) and dsh (`dsh`, including checksummed `.jsonl.zstd` logs),
  each Supported, with a synthetic fixture, discovery rules and a
  `context-pack --refresh` root.
- `claude` and `opencode2` are accepted as aliases of `claude-code` and
  `opencode` by `enroll --provider` and `context-pack --native-session`.
- harness-relay bot stores: `context-pack --refresh` and
  `enroll --include-bots` read each bot's OpenCode, Pi Durable, dsh and
  OpenClaw stores named in `~/.harness-relay/bots/*.toml`.
  `HARNESS_RELAY_BOTS_DIR` overrides that directory, and `HERMES_HOME` adds a
  Hermes root to `context-pack --refresh`.
- Global `--lock-timeout SECONDS` (default 5): how long a write command waits
  for another writer before exiting 75.
- `status --exact`, `verify --full`, `ingest --no-rebuild`,
  `context-pack --no-file-effects`, and `--include-unrecognized` on
  `discover`, `ingest`, `sync` and `watch`. `status` also shows each
  provider's newest cursor time.
- **Encryption.** `encrypt-key --key-file PATH` and `--keychain` keep the key
  outside the vault, and move an existing in-vault key there.
  `encrypt-key --status` and `--reencrypt [--dry-run]`. `backup --include-key`.
  The vault setting `index_sealed_payloads` puts encrypted records in the
  search index.
- **Context Packs.** The `harness_injected` trust label, `origin` elisions
  that name an unresolved `selector`, the normative contract
  `docs/contracts/context-pack.md`, a committed golden pack, and
  `ContextPack::verify_json` for consumers.
- `gc` also removes temporary files left by interrupted blob writes and reports
  `temp_files_removed`.
- `sessions` and `session` show each session's `source_id`, the id
  `delete --source-id` takes, and `session` also shows its source path.
- **Releases** are built and signed in CI with keyless Sigstore cosign:
  `SHA256SUMS` and `SHA256SUMS.bundle` cover every asset. Draft GitHub
  releases take their notes from this changelog. Each archive carries the
  licence texts of its dependencies.
- A security policy with private reporting (`SECURITY.md`) and the Contributor
  Covenant 2.1 Code of Conduct.
- Reference documentation for every command, exit code, environment variable
  and vault file, checked against the binary by a test, and a claim matrix
  whose cited tests are checked to exist.
- Library: `Vault::open_read_only`, `*_with_lock_timeout` constructors,
  `VerifyOptions`, `StoreError::Busy` and `StoreError::SchemaUpgradeRequired`.

### Changed

- **BREAKING:** `--ndjson` prints one compact JSON value per line: a command
  that returns a list prints one element per line. `--json` and `--ndjson`
  cannot be combined.
- **BREAKING:** exit codes. A command line that does not parse exits 64; a
  vault that stays busy exits 75; `delete` with a blob removal still pending
  exits 2 (it was 3); `context-pack --native-session <provider>:latest` with no
  ingested session exits 5 (it was 1); an ingest pass that skipped every source
  exits 2; `lineage` of an unknown session exits 5 (it printed an empty graph
  and exited 0); `context-pack` without a selector exits 64 (it was 5). The
  full table is `docs/reference/exit-codes.md`.
- `ingest`, `sync` and `watch` refuse a `--root` that does not exist instead
  of finishing a pass that read nothing.
- Read commands (`status`, `verify`, `search`, `sessions`, `context-pack`
  without `--refresh`, …) take no lock, so they work while a sync is writing.
  Writers wait up to `--lock-timeout`. A `context-pack --refresh` that fails or
  finds the vault busy only warns and builds the pack from what is already
  ingested; `watch` skips a busy pass; `sync --enrolled` exits 0 and logs
  `lock_busy`.
- A read command on a vault written by an older version upgrades its schema
  once. `config`, `sync` and `watch` no longer create an empty vault.
- **BREAKING:** discovery is scoped. `enroll` and `context-pack --refresh` walk
  each provider's session directory (for example `~/.claude/projects`,
  `~/.codex/sessions` and `~/.codex/archived_sessions`,
  `~/.pi/agent/sessions`) instead of whole homes. Files are classified by
  their path below the walk root, a provider's enrolled session directory is
  read only by that provider's adapter, and `.git`, `node_modules`, caches,
  virtual environments and OpenCode's `snapshot/` are not walked.
- **BREAKING:** `.jsonl` and SQLite files that no provider claims are skipped
  and counted as `unrecognized` instead of being ingested with the generic
  `reference` adapters. `--include-unrecognized` reads them.
- **BREAKING:** a handoff marker counts only as the whole first line of a
  session's first user-authored message. A marker after anything but
  whitespace, or in tool output, file contents, injected context or a later
  message, is ordinary text.
- SQLite stores updated in place (OpenCode, Hermes, OpenClaw, Goose, Pi
  Durable) are recorded as one new observation per changed row instead of
  being ingested again in full. A new `source_row_versions` table keeps a
  change version per row; a source's generation resets only when its file is
  replaced or shrinks.
- An unchanged JSONL file is not re-read or re-hashed, and an unchanged SQLite
  store (including its WAL) is not copied again. A SQLite snapshot is taken in
  one backup step that waits at most 30 seconds for the agent's writer; the
  next pass retries.
- A large first ingest stops each source after 10,000 batches per pass and
  reports it as `partial`; the next pass continues. Cursor and batch rows stay
  small.
- Claude Code subagent (sidechain) turns are their own child sessions, and
  events order by timestamp (parser 0.3.0).
- OpenCode, Hermes, Goose and OpenClaw sessions and events carry RFC 3339
  times (Goose milliseconds converted). `sessions` and `<provider>:latest`
  order by time, and a session without one never sorts first.
- `context-pack --refresh` reads each origin's stores with that provider's
  adapter. Context Packs list the primary origin's turns last and keep them
  longest; `--logical-session` alone makes the most recently active segment
  the primary; `--no-file-effects` leaves out all of `working_state`;
  `budget.token_estimate` is exact; times come from the evidence; Claude Code
  and Codex tool results count as tool output; the schema is open for additive
  fields.
- Search quotes each term as a phrase (so `foo-bar` and `src/main.rs` match),
  orders hits by relevance, and returns an error for a query it cannot run.
- Codex, Hermes and OpenClaw move from the retired Experimental class to
  Supported; Pi, Claude Code, Grok and OpenCode stay GA. Capability flags
  match the rows each adapter emits (Claude Code supports subagents). Parser
  versions: Pi 0.2.1, Claude Code 0.3.0, Codex 0.2.2, Grok 0.2.1, OpenCode
  0.2.2, Hermes 0.2.2, OpenClaw 0.2.1, Goose 0.2.2, Prime 0.2.1, Pi Durable
  0.2.2, dsh 0.2.1. The source manifest inventory is schema 3.
- A later observation of a session merges its metadata into the stored row
  instead of replacing it.
- **BREAKING:** encryption keeps no plaintext copy of an encrypted record in
  `vault.sqlite3`. The key's fingerprint is pinned, and a missing or different
  key fails closed; `TRACE_VAULT_KEY_FILE` must hold the vault's own key.
  Encrypted records are not searchable unless `index_sealed_payloads` is on.
  New encrypted blobs use the `TV02` format, which names its key; `TV01` is
  still read.
- **BREAKING:** `restore` keeps an existing destination, moving it aside to
  `<name>.pre-restore-<id>`, and exits 75 when the destination is busy. It no
  longer opens, creates or waits for the vault named by `--vault`; it only
  reads that vault's key file when looking for an in-vault key.
  `restore --json` prints the full report. Backup manifests are schema 3.
- **BREAKING:** `retention`'s report field `raw_tombstoned` is now
  `raw_excluded`.
- Schema `user_version` 5 → 8: v6 adds `source_row_versions`, v7 drops four
  unused tables, v8 adds sealed-row flags. Older binaries refuse the upgraded
  vault.
- **BREAKING (packagers):** each release archive holds a fixed file list:
  `bin/`, `docs/`, `licenses/`, `sbom/`, `share/completions/`,
  `PROVENANCE.json` and `SHA256SUMS`.
- `VERSION` may be a SemVer pre-release, and a release tag must be exactly
  `v` + `VERSION`, so the binary reports the tagged version.
- The documentation site deploys from `master` only.
- `--help` uses public wording and lists the exit codes and environment.
  Every command and option has help text, and each command's summary fits on
  one line. `delete` without exactly one of `--raw-record-id` and
  `--source-id`, and `config --set` without `--value`, are usage errors
  (exit 64).
- **BREAKING (Rust API):** `Vault::open` waits for the writer lock and can
  return `StoreError::Busy`; `Elision` has a `selector` field; `TurnTrust` has
  a `HarnessInjected` variant; `rebuild_search_index` is private.
- Dependencies updated.

### Deprecated

- Nothing.

### Removed

- **BREAKING:** the `TRACE_VAULT_STATUS_EXACT` and `TRACE_VAULT_FULL_INTEGRITY`
  environment variables. Use `status --exact` and `verify --full`.
- **BREAKING:** detached OpenSSL `.sig` release signatures,
  `scripts/sign-release.sh` and `just sign`. Releases are signed with cosign.
- The `TRACE_VAULT_INJECT_COMMIT_FAIL[_AFTER]` test hooks from release builds.
  They exist only in builds with the `fault-inject` feature.
- The unused `snapshots`, `process_locks`, `path_allowlist` and
  `schema_observations` tables (migration v7).
- The `SECRETTOKEN` redaction rule and the claim of a LIKE search fallback.
- Building the search index implicitly during a read.
- Library: `HashAlgo::Blake3`, `canonical_json_string`,
  `record_schema_observation`, and the `blake3` and `directories`
  dependencies.
- Internal release-review documents, dogfood evidence and
  `scripts/live-dogfood-step.sh`.

### Fixed

- Read commands and Context Packs no longer fail while a sync or an enrolled
  job is writing.
- A JSONL line over the record limit (16 MiB; 32 MiB for Codex) is quarantined
  as a hash stub instead of stalling its source.
- One unreadable or unopenable file no longer aborts the whole run.
- A failed final cursor commit is reported instead of dropped.
- A SQLite table without a rowid no longer breaks the source inventory.
- A snapshot no longer hangs under an active writer.
- `conformance` runs from an installed binary: the SQLite fixtures are
  embedded.
- `--rebuild` and `--include-file-effects` can be turned off.
- An open error (busy, newer schema, corruption) no longer falls through to
  creating a new vault.
- The home directory is found on Windows (`USERPROFILE`).
- `provider:latest` is that provider's newest session, not the first match in
  a global list.
- Context Packs: an unresolved selector was dropped silently; a budget trim
  could drop the primary origin first; the hard cap was quadratic.
- Search: query errors were swallowed, and punctuation queries found nothing.
- Derived rebuilds are byte-stable.
- Blob writes are atomic, and a damaged existing blob is rewritten instead of
  trusted.
- `ingest --force-rescan` no longer rewrites encrypted records as plaintext or
  clears quarantines, and a blob that another record still references is kept
  when a delete drains.
- `restore` over an existing vault no longer deletes it, its key or its
  enrollment.
- `TRACE_VAULT_KEY_FILE` can no longer split a vault across two keys, and
  enabling encryption over existing blobs no longer causes false `verify`
  failures.
- OpenClaw: JSONL messages keep the session established earlier in the file;
  replay rows carry a handoff marker only in the first user prompt; and
  `subagent_runs` rows are their own sessions, linked to their parent.
- `watch --once` exits 2 when its pass records errors.
- `sessions` text output shows each session's source path, and prints the
  native session id plainly instead of as `Some("…")`.
- Shell completions list every command.
- A blob whose path cannot be canonicalized is not unlinked by a delete.
- The binary's version matches the release tag.
- Error messages name the path an I/O error happened on, no longer repeat the
  underlying error twice, and say how to find the id when `delete` is given
  one the vault does not have.

### Security

- Redaction: an `Authorization: Bearer` value could leak; vendor key formats
  (including Anthropic, OpenAI project and service keys, GitHub, GitLab, AWS,
  Google, xAI, Hugging Face, Stripe and Slack), private keys, JWTs and
  credentialed URLs are now redacted. Free-text rules also run inside JSON
  string values, secret keys match in camelCase, snake_case and kebab-case,
  redaction runs before the search index's size cap, and redaction fails
  closed. `--redaction strict` also masks high-entropy tokens.
- Handoff markers are accepted only on line 1 of a session's first
  user-authored message, so a marker in tool output or a file can no longer
  forge lineage or steer a deletion cascade.
- Context Pack turns are trust-labelled; user-role text a harness inserted is
  `harness_injected`, and the contract requires consumers to fence every turn
  with a per-pack random delimiter.
- Encrypted oversized records keep no plaintext copy in the database, the key
  can live outside the vault, and its fingerprint is pinned. Content hashes
  and Context Pack `integrity` are documented as corruption detection, not
  tamper evidence.
- Discovery refuses the home directory, its ancestors and mount points as
  walk roots.
- `export --ndjson-events` redacts event payloads unless `--include-raw` is
  given. Exports, backups and `context-pack --out` files are owner-only.
- No test hooks in release builds, and no documentation advises deleting
  `vault.lock`.
- Release workflows use least-privilege tokens and tokenless checkouts, enforce
  the archive file list, and refuse to release while the security contact in
  `SECURITY.md` or `CODE_OF_CONDUCT.md` is a placeholder.

### Upgrading

- **Back up the vault and its key first.** The migration to schema 8 is one
  way: an older binary refuses the upgraded vault.
- Run `trace-vault rebuild` once. Until then `verify` notes
  `search_index_stale`.
- Scripts that read `--ndjson` get one element per line for list commands.
- Exit codes: treat 75 as "retry later" and 64 as a usage error. `delete`
  reports a pending blob removal as 2, and `<provider>:latest` with no session
  exits 5. `--lock-timeout 0` makes a writer fail at once instead of waiting.
- Replace `TRACE_VAULT_STATUS_EXACT=1` with `status --exact` and
  `TRACE_VAULT_FULL_INTEGRITY=1` with `verify --full`.
- Enrolled vaults: run `trace-vault enroll --commit` again so the job reads the
  provider session directories. Files outside them that you relied on being
  ingested need `--root` or `--include-unrecognized`.
- The first pass over each changed SQLite store re-reads it once to record row
  versions, and stores nothing new for unchanged rows.
- Claude Code subagent turns ingested before stay in their parent session;
  only new lines are split. To split old ones, ingest `~/.claude/projects` into
  a new vault.
- Encrypted vaults: run `encrypt-key --status`, then `encrypt-key --reencrypt`
  to seal records written before; consider `encrypt-key --key-file PATH` (or
  `--keychain`) to move the key out of the vault. `TRACE_VAULT_KEY_FILE` must
  point at the same key.
- Packagers: the archive file list is fixed; verify downloads with cosign
  (`docs/getting-started/install.md`), not `.sig` files.
- Library users: open read-only handles with `Vault::open_read_only`, handle
  `StoreError::Busy`, match `TurnTrust` with a wildcard arm, and set
  `Elision::selector` when constructing an `Elision`.

## [1.0.0-beta.1] — 2026-09-18

First public pre-release. Its binary reports version `1.0.0`.

### Added

- Read-only ingest of Pi, Claude Code, Grok, OpenCode, Codex, Hermes and
  OpenClaw session stores into a local SQLite vault with raw, canonical and
  derived layers.
- `sync`: re-ingest the roots the vault tracks; `sync --root` adds one.
- `watch`: a foreground loop that syncs every 5 seconds; `--once` runs one
  pass.
- `context-pack`: a bounded, deterministic Context Pack for continuing a
  session in another harness, with `--refresh` to ingest the origin's stores
  first and `<provider>:latest` to pick a provider's newest session.
  Contract: `docs/contracts/context-pack.v1.schema.json`.
- Cross-harness handoff lineage: a `[trace-vault:handoff …]` marker ingests as
  a `handoff` edge and a logical session id. `verify` reports an un-ingested
  origin as incompleteness and a cycle as a failure, and deleting an origin
  cascades to its seeds.
- `sessions` reports each session's source path and orders by event time.
- Library: `Vault::known_roots` and `tv_ingest::provider_roots`.

### Changed

- Provider classes: Pi, Claude Code, Grok and OpenCode are GA; Codex, Hermes
  and OpenClaw are Experimental.
- Schema `user_version` 4 → 5 (an index for `sessions`).
- Grok's default root is `~/.grok/sessions`.
- `context-pack --refresh` ingests only, without the global derived rebuild,
  and skips the rebuild entirely when nothing new was ingested.

### Removed

- StarTrace provider support.
- The no-op `--force-dev-insecure` flag, and unused library items
  (`DomainError::Compatibility`, `JsonlError::InvalidUtf8`,
  `ContextPack::estimate_tokens`).

### Fixed

- `installations.roots_json` records every ingest's roots, so `sync` sees a
  root added after the first ingest.
- A refresh rebuilds derived projections when the vault has never been
  derived.
- `verify`'s "no raw rowids retained" note for SQLite high-water marks could
  never be reached.

### Notes

- Not a sole archive: keep the agents' own session history.
- Usage and cost figures are provisional, not invoice-grade.

## [0.1.0-alpha.4] — 2026-07-30

### Fixed

- SQLite batches that read no rows still commit their cursor stage (OpenCode
  and Hermes multi-table stores).
- The vault's installation id is a stable per-vault UUID, independent of root
  order.
- Encryption fails closed without a key.
- Deletion is by provenance only, with no global content-hash tombstones.
- `verify` fails on blob, tool and edge orphans, and counts decode failures.
- StarTrace adapter fixes.

## [0.1.0-alpha.3] — 2026-07-30

### Added

- `scripts/fault-kill-harness.sh` and commit fault-injection hooks for crash
  testing.
- Restore stages the backup and verifies it before adopting it.
- Dual-build comparison and fixture-accounting scripts; CI Actions pinned to
  commit SHAs.

## [0.1.0-alpha.2] — 2026-07-30

### Fixed

- The ingest cursor no longer advances past a failed batch.
- Deletion redacts vault content and stops it coming back in search after a
  rebuild.
- `verify` runs SQLite's `integrity_check` and checks raw records, blobs and
  tombstoned search content.
- Session ids are scoped to the installation; tool calls and results are
  paired; occurrences are recorded.
- StarTrace adapter rewrite.

### Notes

- Dual-licensed Apache-2.0 OR MIT.

## [0.1.0-rc.1] — 2026-07-30

Withdrawn before release; superseded by `0.1.0-alpha.2`.
