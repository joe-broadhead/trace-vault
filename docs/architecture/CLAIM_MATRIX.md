# Product claim → evidence matrix (Blood `0.0.25` edition)

Machine-oriented companion to [`docs/release/RC_GATE.md`](../release/RC_GATE.md) and [`docs/release/STATUS.md`](../release/STATUS.md). Historical Rust `1.0.0` evidence is preserved on branch `rust-archive` (tag `rust-archive-9431342`).

Severity: **B** = release blocker if unmet. **A** = must be honest (may be soft-fail/incomplete with documented non-claim). **S** = required only for sole-archive language (refused; see [`V1_SOLE_ARCHIVE_DECISION.md`](../release/V1_SOLE_ARCHIVE_DECISION.md)).

| Claim | Severity | Evidence command / artifact | Milestone |
|-------|----------|-----------------------------|-----------|
| Read-only source access | B | SQLite open URI RO (`file:...?mode=ro`, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`) + online backup; adapters never write native | core |
| Zero silent drops / accounting | B | `verify`, ingest stats, quarantine rows | core |
| Lossless raw provenance | B | `raw_records` + coordinates + hashes; unit + `tv/tests.blood` (`TV-01`..`TV-25`) | core |
| Idempotent incremental ingest | B | `tv/tests.blood` batch/cursor + mid-file rewrite tests | core |
| Atomic cursor/data commits | B | Checked SQLite transactions in `tv/store.blood` (`TV-02`) | core |
| WAL snapshots / JSONL cursors | B | `tv/ingest.blood` snapshot + bounded `pread` JSONL resume tests | core |
| Stable rebuild identities | B | `id_from_parts`, atomic single-transaction `rebuild` in `tv/ops.blood` | core |
| Branch/lineage fidelity | B | `lineage` CLI, derive branches, handoff cycle detection | core |
| Conservative dedup | B | `same_content` correlations | core |
| Redaction before FTS | B | `tv/redact.blood` linear-time multi-stage redactor (`TV-08`), search tests | core |
| Deletion by provenance | B | Transitive handoff-cascade + dual-provenance `delete` (`TV-07`) | core |
| Zero-drop verify certificate | A | 10-invariant `verify` is strong but not a complete zero-drop cert on multi-GB vaults; docs must not overclaim | core |
| Schema drift visibility | B | fingerprints, `doctor`, quarantine | core |
| Bounded resources | B | `TV_MAX_RECORD_BYTES`, `TV_MAX_BATCH_SIZE`, `bench/compare.py` | core |
| Deterministic exports | B | `export` + RFC 8259 canonical JSON encoding in `tv/domain.blood` | core |
| Backup/restore/rebuild | B | Manifest-verified `backup`/`restore` (`TV-03`/`TV-04`) + `scripts/encrypted-backup-drill.sh` | core |
| Provider fixture claims | B | `fixtures/providers/*`, `./tv/trace-vault --json conformance fixtures/providers` | core |
| Provider GA claims | B | Only providers marked GA in [`SUPPORT_MATRIX.md`](../providers/SUPPORT_MATRIX.md) | S0 |
| Private FS defaults | B | `0o700`/`0o600`, `O_NOFOLLOW`/`O_EXCL` atomic `fsync`ed writes in `tv/c/tv_posix.c` | core |
| Full encryption at rest (`TV02`) | B | OpenSSL `EVP` `aes-256-gcm-v2` + HKDF-SHA256 + AAD binding (`TV-18`), `encrypt-key` / `encrypt-key --migrate`; `encryption_scope = "full"` eliminates plaintext payloads and FTS by default while operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite | core |
| Zero network capability | B | No `.Net` cap in `tv/package.blood`; `make seal` verifies zero network symbols in `tv/trace-vault` | core |
| Support bundle no raw | B | `support-bundle` omits raw payloads | core |
| Thin C shim & zero Blood deps | B | No `deps` field in `tv/package.blood` (zero third-party Blood package dependencies); `make check` enforces `tv/c/` (`tv_abi.h`, `tv_sqlite.c`, `tv_crypto.c`, `tv_zstd.c`, `tv_posix.c`) `< 1,000` LOC + strict `-Werror`; `THIRD_PARTY_NOTICES.md` | core |
| Memory safety (native shim) | B | `make sanitize` (`blood test --dev --asan` and `--ubsan`) | core |
| Checksums + detached signatures | B | `scripts/sign-release.sh` (OpenSSL SHA-256 `.sig`), `scripts/version_check.sh`, `scripts/check_action_pins.sh` | S2 |
| Platforms macOS + Linux | B | Required CI matrix: `blood (macos-latest)`, `blood (ubuntu-latest)` ([`PLATFORM_MATRIX.md`](../release/PLATFORM_MATRIX.md)) | S2 |
| Windows | soft | Not currently CI-verified for POSIX `openat`/`O_NOFOLLOW`/`flock` shim | S2 |
| Accelerated fixture soak | B | `TRACE_VAULT_BIN=./tv/trace-vault SOAK_CYCLES=20 ./scripts/soak.sh` ([`SOAK.md`](../release/SOAK.md)) | S1 |
| Multi-day live soak | S | Operator-owned; required before any sole-archive claim ([`SOAK.md`](../release/SOAK.md)) | post-1.0 / sole-archive |
| Sole archive / delete natives | S | Explicitly **refused** ([`V1_SOLE_ARCHIVE_DECISION.md`](../release/V1_SOLE_ARCHIVE_DECISION.md)) | refused |
| Invoice-grade usage | soft | Provisional; labeled non-authoritative | refused as hard claim |
| Branch protection & review | B | [`BRANCH_PROTECTION.md`](../release/BRANCH_PROTECTION.md) (`strict: true`, `enforce_admins: true`) | S3 |
| Manual publication | B | **Repository maintainer only** — not automatable | S3 |

CI entrypoints: `make ci`, `.github/workflows/ci.yml`, `.github/workflows/docs.yml`.
