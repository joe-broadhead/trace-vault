# Release status (honest)

**Status:** **alpha** — **not** a public-release candidate.  
**Repository:** remains **private**. Do not publish.

## Why alpha (not RC)

External audit of `89470de` found release-blocking defects. Remediation train starting at that tip addresses:

1. Silent cursor skip on failed batches — **fixed**
2. StarTrace binary schema + hash + per-session cursor — **fixed** (fixtures regenerated)
3. Deletion resurrection via rebuild — **fixed** (redact + anti-tombstone + filtered FTS rebuild)
4. Thin `verify` — **expanded** (integrity_check, hashes, blobs, tombstone leaks)
5. Installation-scoped session IDs, tool lifecycle merge, auto-occurrences — **fixed**
6. Independent review / final gate falsely closed — **reopened in Linear**

## Progress since alpha.2 base

| Item | Status |
|------|--------|
| Deterministic commit-fail inject + cursor proof | Done (`TRACE_VAULT_INJECT_*`, tests) |
| Process-kill harness (`kill -9` mid-ingest) | Done (`scripts/fault-kill-harness.sh`) |
| Atomic restore staging + verify-before-adopt | Done |
| Actions pinned by full commit SHA | Done |
| Dual release build compare | Done (`scripts/dual-build-compare.sh`) |
| Fixture accounting reconciliation | Done (`scripts/fixture-accounting.sh`) |

## Remaining before any RC claim

- Sustained **live** dogfood on real provider home dirs (optional human)
- Branch protection **enabled** on GitHub (Joseph settings)
- Byte-identical multi-machine reproducible builds (best-effort on macOS)
- Human independent review with retests (JOE-1447)
- Joseph explicit approval while private (JOE-1449)

See `docs/release/RC_GATE.md` (NOT APPROVED).
