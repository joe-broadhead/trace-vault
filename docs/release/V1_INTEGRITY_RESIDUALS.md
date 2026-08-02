# v1.0.0 integrity residuals — close or demote

**Linear:** [JOE-2169](https://linear.app/joe-broadhead/issue/JOE-2169)  
**Date:** 2026-08-02

Each former “remaining before RC” item is either **closed** with evidence or
**demoted** so v1.0.0 does not claim it.

| Residual | Disposition | Notes |
|----------|-------------|-------|
| Dual-table projection generations | **Demoted** | Single IMMEDIATE rebuild transaction is the atomicity model; dual generations not claimed |
| StarTrace upstream-pinned fixtures | **Tracked** | JOE-2168; until pin lands StarTrace stays **Experimental** |
| Full canonical re-projection vs raw | **Demoted** | Partial checks (search_docs↔payload, adapter reproject on restore) ship; full entity reproject not a 1.0.0 hard claim |
| Faster full-vault verify (O(raw) re-hash) | **Demoted** | Documented ops cost; `FULL_INTEGRITY` remains available; not a zero-drop cert claim |
| Live soak ≥500/21d | **Demoted from ship-blocker** | Required for sole-archive upgrade only (`V1_SOLE_ARCHIVE_DECISION.md`); ship uses fixture soak + dogfood snapshot |
| Grok `costUsdTicks` USD scale | **Demoted** | Provisional; usage non-invoice |
| Branch protection | **Closed** | `BRANCH_PROTECTION.md` |

## Verify honesty statement

`verify.ok` means the implemented integrity suite passed. It is **not** a
mathematical certificate that every historical silent-loss class is impossible
on every vault size. Operators needing stronger assurance should run
`FULL_INTEGRITY` and retain natives (not sole archive).
