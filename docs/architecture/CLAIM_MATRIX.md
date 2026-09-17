# Product claim → evidence matrix (v1.0.0)

Machine-oriented companion to `docs/release/RC_GATE.md` and `docs/release/STATUS.md`.

Severity: **B** = release blocker for public 1.0.0 if unmet. **A** = must be honest (may be soft-fail/incomplete with documented non-claim). **S** = required only for sole-archive language (not claimed in 1.0.0).

| Claim | Severity | Evidence command / artifact | Milestone |
|-------|----------|-----------------------------|-----------|
| Read-only source access | B | SQLite open URI RO + online backup; adapters never write native | core |
| Zero silent drops / accounting | B | `verify`, ingest stats, quarantine rows | core |
| Lossless raw provenance | B | `raw_records` + coordinates + hashes; unit + fault tests | core |
| Idempotent incremental ingest | B | `crash_boundary_batch_idempotent` | core |
| Atomic cursor/data commits | B | `commit_batch` transaction | core |
| WAL snapshots / JSONL cursors | B | `sqlite_snap`, `jsonl` resume tests | core |
| Stable rebuild identities | B | `property_identity`, `rebuild` | core |
| Branch/lineage fidelity | B | `lineage` CLI, derive branches | core |
| Conservative dedup | B | `same_content` correlations | core |
| Redaction before FTS | B | `derive::redact_text`, search tests | core |
| Deletion by provenance | B | `delete_by_provenance_tombstones` | core |
| Zero-drop verify certificate | A | Full `verify` is strong but not a complete zero-drop cert on multi-GB vaults; docs must not overclaim | core |
| Schema drift visibility | B | fingerprints, doctor, quarantine | core |
| Bounded resources | B | max_record_bytes, batch_size, scale_budgets | core |
| Deterministic exports | B | `export` + deterministic JSON encoding | core |
| Backup/restore/rebuild | B | `backup_restore_roundtrip` (+ live drill when disk allows) | core |
| Provider fixture claims | B | `fixtures/providers/*`, conformance | core |
| Provider GA claims | B | Only providers marked GA in SUPPORT_MATRIX | S0 |
| Private FS defaults | B | 0700/0600 tests | core |
| Optional blob encryption | B | `encryption_roundtrip_and_permissions` | core |
| Support bundle no raw | B | `support_bundle_has_no_raw_payload_field` | core |
| License allowlist | B | `cargo deny` CI | S2 |
| Checksums + SBOM + provenance | B | `scripts/release-candidate.sh` | S2 |
| Detached signatures | B | `scripts/sign-release.sh` (openssl) | S2 |
| Platforms macOS+Linux | B | CI matrix ubuntu+macos | S2 |
| Windows | soft | experimental; not release-blocking | S2 |
| Accelerated fixture soak | B | `scripts/soak.sh` + report | S1 |
| Multi-day live soak 500/21d | S | `SOAK_PROGRESS.md` — required before sole-archive | post-1.0 / sole-archive |
| Sole archive / delete natives | S | Explicitly **not claimed** in 1.0.0 | refused |
| Invoice-grade usage | soft | Provisional; labeled non-authoritative | refused as hard claim |
| Independent review | B | `docs/release/INDEPENDENT_REVIEW.md` + freeze re-review | S3 |
| Manual publication | B | **Joseph only** — not automatable | S3 |

CI entrypoints: `just ci`, `.github/workflows/ci.yml`, `./scripts/release-candidate.sh`.
