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

## Remaining before any RC claim

- Real process-kill fault harness (not smoke-only)
- Sustained private dogfood on live provider stores
- Branch protection enforced on GitHub
- Actions pinned by SHA + dual reproducible builds
- Human independent review with retests
- Joseph explicit approval while private

See `docs/release/RC_GATE.md` (reverted to non-approved).
