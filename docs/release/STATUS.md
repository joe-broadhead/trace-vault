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

## Progress (alpha.4)

| Item | Status |
|------|--------|
| StarTrace domain `startrace.session.event.v1` + chain/seq/head checks | Done (fixtures still generator-based, not upstream binary) |
| SQLite stage cursor-only commits | Done |
| Stable install_uuid | Done |
| Encryption fail-closed + decrypt read | Done |
| Provenance-only deletion (no hash collateral) | Done |
| Verify stricter `ok` | Improved (still sampled / not full zero-drop cert) |

## Remaining before any RC claim

- StarTrace fixtures from **pinned upstream binary** (not only local generator)
- Full unsampled zero-drop verify + exact fixture equality
- Sustained **live** dogfood (JOE-1428 must stay open)
- Branch protection enabled on GitHub
- Human independent review (JOE-1447)
- Joseph approval (JOE-1449)
- Deeper OpenCode parts / Hermes tools / Codex sessions

See `docs/release/RC_GATE.md` (NOT APPROVED).
