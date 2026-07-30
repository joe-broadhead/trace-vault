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
| Inline raw hash verify uses serde `inline` (not dead `Inline`) | Done |
| Tool incompleteness vs dangling tool refs (hard fail) | Done |
| JSONL partial-tail + same-size rewrite reset + generation in coords | Done |
| StarTrace head failure still extracts events (no suppress/loop) | Done |
| Grok native session id (no global `default` collapse) | Done |
| Usage tokens/costs derivation | Improved (tick scale provisional; estimates approximate) |

## Remaining before any RC claim

- Full unsampled zero-drop verify (including encrypted/compressed blob content when keyed)
- StarTrace fixtures from **pinned upstream binary** (not only local generator)
- Sustained **live** dogfood (JOE-1428 must stay open) — do not ingest irreplaceable histories until re-audit
- Confirm or document Grok `costUsdTicks` USD scale with upstream evidence
- OpenCode **part** stage completeness, Hermes/Codex depth
- Branch protection, human independent review (JOE-1447), Joseph approval (JOE-1449)
- Atomic staged rebuild; deterministic export; advisory cargo-deny

See `docs/release/RC_GATE.md` (NOT APPROVED). **Still REJECT for irreplaceable live archives until independent re-audit of P0s.**
