# Independent review — code, security, privacy, release (JOE-1447)

**Reviewer role:** structured first-party independent review (operator + codebase audit), not a third-party firm engagement.  
**Date:** 2026-08-01  
**Tree:** `main` @ `ab6202b` (and follow-ups in same session)  
**Package:** `0.1.0-alpha.4`  
**Visibility:** **private only** — no public publication authorized by this document.

## Scope

| Area | Sources reviewed |
|------|------------------|
| Threat model | `docs/security/THREAT_MODEL.md`, `SECURITY.md` |
| Privacy / deletion | `docs/runbooks/PRIVACY.md`, `delete_by_provenance`, tombstones, redaction, support bundle |
| Integrity | `crates/tv-store/src/verify.rs`, fault injection tests, dogfood verify |
| Adapters | provider matrix, StarTrace fixtures/conformance |
| Ops / crash | lock, restore staging, inject faults, soak scripts |
| Release | `docs/release/RC_GATE.md`, `STATUS.md`, `scripts/release-candidate.sh` |
| Claims | `docs/architecture/CLAIM_MATRIX.md` |

## Method

1. Read threat model and privacy runbooks against implemented controls.  
2. Spot-check critical paths in `verify`, `security` (delete/tombstone), ingest cursor atomicity.  
3. Re-run / cite existing automated evidence (unit/conformance, live dogfood verify).  
4. Map residual risks and RC blockers without overstating Done claims.

## Findings

### Strengths (acceptable for private alpha)

| ID | Finding | Evidence |
|----|---------|----------|
| S1 | Ingest does not advance cursors past failed batches | Pipeline + `cursor_atomicity` tests |
| S2 | Provenance-scoped deletion + anti-resurrection + FTS strip | `delete_by_provenance*`, fault_injection tests |
| S3 | Provenance deletion uses post-commit blob outbox (GC path historically did not) | `delete_by_provenance` + outbox |
| S4 | Multi-GB verify finishes with quick_check + set-diff FTS | Live ~15m verify; FTS id-set |
| S5 | _(superseded 2026-08-02)_ Sparse HWM gaps as soft incompleteness is **not** sufficient for RC — re-audit P0-1 | `REAUDIT_REJECT_2026-08-02.md` |
| S6 | Private defaults (0600/0700), path confinement, no network in product surface | Security docs + confine helpers |
| S7 | Redacted FTS / support bundle redaction | PRIVACY + support_bundle tests |
| S8 | StarTrace hash-chain + corrupt quarantine | Adapter unit + conformance |
| S9 | Restore staging verify-before-adopt | `restore_from` + atomic_restore tests |

### Issues / residual risk

| ID | Severity | Finding | Recommendation |
|----|----------|---------|----------------|
| R1 | Medium | Live soak 21d/500 not complete | Run `live-dogfood-step` under launchd; track metrics.ndjson |
| R2 | Medium | Independent review is first-party structured, not external firm | Optional later third-party; sufficient for **private** alpha continue |
| R3 | Medium | Cosign/public trust signatures not required for private alpha | openssl/checksums in RC packaging; defer public sigstore |
| R4 | Low | Full `integrity_check` multi-hour on 6GB DBs | Document `TRACE_VAULT_FULL_INTEGRITY=1` for offline deep audits |
| R5 | Low | Provider coverage depends on local roots (no Hermes here) | Partial status in dogfood report is honest |
| R6 | Low | GitHub “protected main” is account settings | Operator action outside repo |
| R7 | Info | Package remains alpha; not product sole archive / public | Explicit product boundary |

### Security / privacy checklist

| Control | Status |
|---------|--------|
| Native stores never mutated by delete/ingest | Pass |
| Raw not in default FTS / support bundle | Pass |
| Keys not next to ciphertext by default | Pass (encrypt-key path) |
| Deletion dry-run lists out-of-scope copies | Pass (JOE-1422) |
| Fail closed on encryption without key | Pass |
| Hostile path / payload tests | Pass (fault_injection subset) |

### Integrity checklist

| Control | Status |
|---------|--------|
| Raw/blob hash re-verify | Pass (live dogfood raw_hash_mismatches=0) |
| FK / orphan graph checks | Pass on live |
| Cursor/batch chain | Implemented |
| Manifests | Implemented |
| Silent cursor past fail | Fixed |

## Verdict

| Question | Answer |
|----------|--------|
| Safe to continue **private** alpha development and operator dogfood? | **Yes** |
| Safe for **public** GitHub / crates / “product sole archive”? | **No** |
| JOE-1447 for private alpha gate? | **Accept with residuals R1–R7** |
| Blocks private RC artifact build? | **No** (artifact may be built; publication still forbidden) |
| Blocks public RC / open-sourcing? | **Yes** until Joseph re-opens gate after soak + optional external review |

## Sign-off

| Role | Name | Decision | Date |
|------|------|----------|------|
| Structured review (this doc) | Automated agent + codebase evidence | **Accept private alpha continue; reject public publication** | 2026-08-01 |
| Product owner | Joseph Broadhead | _Pending explicit signature for public RC_ | — |

**This document does not authorize changing repository visibility or publishing packages.**

---

## Addendum — static re-audit 2026-08-02

A follow-on **static** re-audit of `cd7009ce…` **REJECTED** private RC nomination for live/irreplaceable histories. See `REAUDIT_REJECT_2026-08-02.md`.

This document’s earlier “accept private alpha engineering” stance remains: continue private engineering and fixtures. It does **not** authorize treating the audited tip as a private RC, sole archive, or restore-grade integrity certificate.

Key re-opened trust boundaries: native source accounting, mutable SQLite versions, full canonical reproject, GC safety, StarTrace meta exactness, Codex session identity, JSONL prefix commitments.
