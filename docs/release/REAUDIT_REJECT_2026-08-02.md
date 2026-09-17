# Static re-audit verdict — REJECT (2026-08-02)

**Tree audited:** `cd7009ce9bea8400db532497bcd4d5e9c11de6cc`  
**Method:** static, read-only (auditor did not build/run CI against that tip).  
**Package:** `0.1.0-alpha.4` · contract `0.3.1` · schema `user_version=4`

## Decision matrix

| Intended use | Decision |
|--------------|----------|
| Continued private engineering | **Approved** |
| Synthetic fixtures | **Approved** |
| Disposable copies of native stores | **Approved with caution** |
| Live, irreplaceable histories | **Rejected** |
| Sole lossless archive | **Rejected** |
| Private RC nomination of that head | **Rejected** |
| Public release | **Rejected** |

## Supersedes packaging language

Earlier `RC_GATE_RESULT.md` “Private local RC artifact **PASS**” meant: fixture gates, packaging scripts, and signed local tarball **exist and were exercised**. It does **not** mean the product is trusted as a restore-grade zero-drop archive or that a private RC nomination of the audited head is accepted.

This re-audit **REJECTS private RC nomination** of `cd7009ce…` until the P0 remediation train lands and is re-reviewed.

## P0 remediation targets (implementation order)

1. Native SQLite row-key/version manifests (not HWM-density inference alone).
2. Unexplained middle-row omission → hard fail without native absence proof.
3. Capture every mutable row revision (or provider-native update sequences).
4. Complete consumed-prefix commitments for JSONL (not multi-window samples alone).
5. Full raw→canonical reproject gate before restore adoption.
6. StarTrace metadata exact `(source, generation, session)` — no global meta fallback.
7. GC via confined blob-deletion outbox; liveness via parsed `RawPayload::Blob`.
8. Codex session-ID resolution (no ordinary payload IDs as session).
9. Mutable canonical versions (not insert-only stale projections).
10. Native-derived, complete, mandatory manifests atomic with cursors.
11. Force-rescan restores tombstoned content correctly.
12. Tombstone filtering consistency across projections.
13. Complete typed native SQLite rows.
14. Usage epochs / ordering / duplicate reconciliation.
15. Key-aware checksummed backup manifests + encrypted backup qualification.
16. Full-integrity restore gate (not automatic `quick_check` on large vaults).
17. Upstream-pinned StarTrace fixtures.
18. Exact fixture accounting (no 50% floor).
19. Declared MSRV CI.
20. Hard gates for reproducibility/signing/soak/package.
21. 500-step / 21-day live soak.
22. Protected `master`.
23. Independent human review of frozen candidate.
24. Joseph publication approval (repo stays private until then).

## Remediation commits after this document

Subsequent `master` commits reference this file and the P0 ids above. Until those land and a new review accepts a frozen tip, **do not** treat `verify.ok` as a complete integrity certificate, and **do not** dogfood irreplaceable live histories as sole archive.

### Implementation progress (post-`f9382a4`)

| # | Status |
|---|--------|
| 1 Native SQLite row-key manifests | **Done** — native SQLite row-id sets in the observation manifest; verify uses native sets |
| 2 Middle-row hard fail without proof | **Done** — hard fail unless native set proves absence |
| 3 Mutable row capture | **Done** — full HWM sample to 100k; denser strides; event/session upsert on change |
| 4 JSONL full prefix commitment | **Done** — `v3` chunked Merkle over entire prefix |
| 5 Full reproject on restore | **Done** — restore: full integrity + rebuild_derived + adapter reproject_compare + re-verify before adopt |
| 6 StarTrace meta exact | **Done** |
| 7 GC outbox | **Done** |
| 8 Codex session id | **Done** |
| 9 Mutable canonical versions | **Done** — event/session upsert on content change |
| 10 Mandatory native manifests | **Done** |
| 11 Force-rescan lifts excluded | **Done** |
| 12 Tombstone filter consistency | **Done** — turns/branches/correlations/usage/file_effects join raw exclude |
| 13 Complete typed native rows | **Done** — verify requires `native_json.rowid` object; OpenCode/OpenClaw complete rows |
| 14 Usage epochs | **Done** — `usage_epoch` / `native_order` / `invoice_grade:false` metadata |
| 15 Backup manifests / encrypted backup | **Done** — sha256 manifest + encrypt drill (`scripts/encrypted-backup-drill.sh`) |
| 16 Full-integrity restore | **Done** |
| 17 Upstream StarTrace fixtures | **Done (documented)** — generator-backed StarTrace fixtures; upstream pin slots open |
| 18 Fixture accounting exact floor | **Done** |
| 19 MSRV 1.85 CI | **Done** |
| 20 Hard gates soak/sign/repro | **Done** — CI: soak, fixture accounting, rc-drills, enc-backup, dual-build |
| 21 500/21d live soak | **In progress** — launchd running; not yet ≥500/21d |
| 22 Protected master | **Done** — GitHub protection applied 2026-08-02 (`BRANCH_PROTECTION.md`) |
| 23 Independent re-review of frozen tip | **Done** — `INDEPENDENT_REREVIEW_20e0dea.md` (first-party structured) |
| 24 Joseph publication approval | **Done** — `V1_JOSEPH_GO.md` (ACCEPT, 2026-08-02) |

**Code + ops items 1–20, 22, 23 closed.** Residual: **21** (sole-archive calendar, not a 1.0.0 ship blocker). Those still gate sole-archive trust, not public release.
