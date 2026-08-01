# Product claim → evidence matrix (alpha — not RC)

Machine-oriented companion to `docs/release/RC_GATE.md`. Severity: **B** = release blocker if unmet.

| Claim | Severity | Evidence command / artifact | Owner |
|-------|----------|-----------------------------|--------|
| Read-only source access | B | SQLite open URI RO + online backup; adapters never write native | M1 |
| Zero silent drops / accounting | B | `verify`, ingest stats, quarantine rows | M1 |
| Lossless raw provenance | B | `raw_records` + coordinates + hashes; unit + fault tests | M1 |
| Idempotent incremental ingest | B | `crash_boundary_batch_idempotent` | M1 |
| Atomic cursor/data commits | B | `commit_batch` transaction | M1 |
| WAL snapshots / JSONL cursors | B | `sqlite_snap`, `jsonl` resume tests | M1 |
| Stable rebuild identities | B | `property_identity`, `rebuild` | M3 |
| Branch/lineage fidelity | B | `lineage` CLI, derive branches | M3 |
| Conservative dedup | B | `same_content` correlations | M3 |
| Redaction before FTS | B | `derive::redact_text`, search tests | M3/M4 |
| Deletion by provenance | B | `delete_by_provenance_tombstones` | M4 |
| Zero-drop verify | A | `verify` JSON: parse_state_counts, raw/blob hashes, FK, manifests, HWM/ranges; exit 0/2/3 | M1 |
| Schema drift visibility | B | fingerprints, doctor, quarantine | M2 |
| Bounded resources | B | max_record_bytes, batch_size, scale_budgets | M4 |
| Deterministic exports | B | `export` + deterministic JSON encoding | M3 |
| Backup/restore/rebuild | B | `backup_restore_roundtrip` (incl. blobs) | M4 |
| Provider fixture claims | B | `fixtures/providers/*`, conformance | M2 |
| Private FS defaults | B | 0700/0600 tests | M4 |
| Optional blob encryption | B | `encryption_roundtrip_and_permissions` | M4 |
| Support bundle no raw | B | `support_bundle_has_no_raw_payload_field` | M4 |
| License allowlist | B | `cargo deny` CI | M5 |
| Checksums + SBOM + provenance | B | `scripts/release-candidate.sh` | M5 |
| Detached signatures | B | `scripts/sign-release.sh` (openssl) | M5 |
| Platforms macOS+Linux | B | CI matrix ubuntu+macos | M5 |
| Windows | soft | experimental; not release-blocking | M5 |
| Multi-day soak | soft | `scripts/soak.sh` accelerated + report | M4 |
| Fuzz/mutation | soft | property + differential + corruption suites; cargo-fuzz optional | M4 |
| Independent review | B | `docs/release/INDEPENDENT_REVIEW.md` | M5 |
| Manual publication | B | **Joseph only** — not automatable | M5 |

CI entrypoints: `just ci`, `.github/workflows/ci.yml`, `./scripts/release-candidate.sh`.
