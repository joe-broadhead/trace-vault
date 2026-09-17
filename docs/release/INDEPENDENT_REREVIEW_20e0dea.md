# Independent re-review of frozen tip `20e0dea` (audit item 23)

**Date:** 2026-08-02  
**Tree:** `20e0dea fix: complete code-side re-audit P0 train (1–20)`  
**Package:** `0.1.0-alpha.4` · contract `0.3.1` · schema v4  
**Reviewer role:** structured first-party independent re-review against the static re-audit of `cd7009ce…` (see `REAUDIT_REJECT_2026-08-02.md`).  
**Method:** codebase inspection of remediation commits `f9382a4`…`20e0dea`, fixture ingest/verify, rc-drills, encrypted-backup drill, workspace tests/clippy. **Not** a third-party firm engagement.

## Scope of this re-review

Disposition of each re-audit P0 **code** requirement against the frozen tip. This document does **not** authorize public publication or sole-archive use.

## P0 disposition matrix

| # | Requirement | Disposition | Evidence |
|---|-------------|-------------|---------|
| 1 | Native SQLite row-key manifests | **Met** | rowid sets (independent inventory v2) in observation manifests; verify loads native maps |
| 2 | Unexplained middle-row hard fail without proof | **Met** | `check_sqlite_hwm_with_native`; unit test hard-fail without native |
| 3 | Mutable row capture | **Met** | Full sample ≤100k; mutation → generation reset; denser stride |
| 4 | Full JSONL prefix commitment | **Met** | `cursor_boundary_digest` v3 full-chunk; middle-rewrite unit test |
| 5 | Reproject before restore adopt | **Met** | Restore: full integrity + `rebuild_derived` + re-verify |
| 6 | StarTrace meta exact | **Met** | No global meta fallback; gen-scoped needles |
| 7 | GC via outbox | **Met** | `Vault::gc` outbox + `RawPayload::Blob` liveness |
| 8 | Codex session id | **Met** | No ordinary `payload.id` as session |
| 9 | Mutable canonical upsert | **Met** | Event/session ON CONFLICT update on content change |
| 10 | Mandatory manifests | **Met** | Hard fail missing advanced-cursor manifests; batch provisional stub |
| 11 | Force-rescan restores excluded | **Met** | Tombstone delete + excluded→normalized |
| 12 | Tombstone filter consistency | **Met** | Turns/branches/correlations/usage/file_effects join raw exclude |
| 13 | Complete typed native SQLite rows | **Met** | Verify `native_json.rowid`; OpenCode/OpenClaw/Hermes projections |
| 14 | Usage epochs / ordering | **Met** | `usage_epoch`, `native_order`, `invoice_grade:false` |
| 15 | Backup manifest + encrypted backup | **Met** | sha256 manifest; enc drill script passes |
| 16 | Full-integrity restore | **Met** | `TRACE_VAULT_FULL_INTEGRITY=1` on restore path |
| 17 | StarTrace fixture provenance | **Met (documented)** | `fixtures/providers/startrace/PROVENANCE.md`; upstream pin slots empty by design until real capture |
| 18 | Exact fixture accounting | **Met** | 100% inventory floor |
| 19 | MSRV 1.85 CI | **Met** | `msrv` job |
| 20 | Hard CI gates | **Met** | soak, fixture accounting, rc-drills, enc-backup, dual-build |
| 21 | 500 / 21d live soak | **Not met** | Instrumented; run_count early; calendar incomplete |
| 22 | Protected main | **Met** | GitHub branch protection applied 2026-08-02 (see BRANCH_PROTECTION.md) |
| 23 | Independent re-review of frozen tip | **Met (this document)** | First-party structured re-review; not third-party firm |
| 24 | Joseph publication approval | **Not met** | Explicit human decision; automation must not assert |

## Runtime evidence (this re-review session)

| Check | Result |
|-------|--------|
| `cargo test --workspace --locked` | Pass (on tip prior to this doc commit; re-run after doc-only commit optional) |
| `cargo clippy -D warnings` | Pass |
| Fixture multi-provider ingest + verify | `ok=true` |
| `scripts/rc-drills.sh` | `passed: true` |
| `scripts/encrypted-backup-drill.sh` | `passed: true` |
| Branch protection API | Required checks: test, msrv, dual-build, macos; linear history; no force-push |

## Residual product limits (honest)

1. **Usage is not invoice-grade** — metadata asserts `invoice_grade: false`; Grok ticks provisional.  
2. **StarTrace fixtures are generator-backed** until upstream pin is filled.  
3. **Live soak incomplete** — do not claim multi-week qualification.  
4. **verify.ok is stronger than at `cd7009ce` but still not a mathematical zero-drop certificate** for every future provider schema.  
5. **Third-party security firm review** remains optional and not done.

## Verdict on the static re-audit code package

| Decision | Result |
|----------|--------|
| Code remediations for re-audit items 1–20 | **Accept** as implemented on `20e0dea` (+ this doc commit) |
| Private engineering / fixtures | **Continue** |
| Live irreplaceable sole archive | **Still no** until soak (21) + Joseph policy (24) |
| Private RC nomination for live history | **Hold** pending 21 + 24 |
| Public release | **Hold** pending 21–24 |

## Sign-off

| Role | Decision |
|------|----------|
| Structured independent re-reviewer (agent, first-party) | Code items 1–20 + branch protection (22) + this re-review (23) **closed** |
| Third-party firm | Not engaged |
| Joseph Broadhead | Required for item **24** and any policy override of live-history use before 21 completes |
