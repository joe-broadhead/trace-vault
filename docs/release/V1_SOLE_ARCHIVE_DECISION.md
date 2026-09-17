# v1.0.0 sole-archive / live-history trust decision

**Linear:** [JOE-2164](https://linear.app/joe-broadhead/issue/JOE-2164)  
**Date:** 2026-08-02  
**Decision owner:** Joseph Broadhead

## Decision

**v1.0.0 does not claim sole-archive trust.**

Operators must keep native provider stores as authoritative. The vault is a
read-only evidence mirror. Do **not** delete irreplaceable live histories and
rely on the vault alone.

## What this allows in release notes

- Public open-source release of the local CLI/library
- Claims backed by CLAIM_MATRIX severity **B** rows
- Honest “not sole archive” language in README / STATUS / SUPPORT

## What this forbids until upgraded

- “Safe to delete Claude/Codex/… natives after ingest”
- Marketing as the only copy of agent work
- Sole-archive severity **S** rows in CLAIM_MATRIX (live soak ≥500/21d + explicit Joseph upgrade)

## Upgrade path (post-1.0.0)

1. Close live soak calendar gate (`SOAK_PROGRESS.md` ≥500 steps / ≥21 days)
2. Live backup → restore → verify on a volume with headroom
3. Freeze tip re-review affirming sole-archive readiness
4. Joseph explicit written upgrade of this decision

Until then, any stronger language is a documentation defect.
