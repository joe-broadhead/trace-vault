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
| OpenCode composite per-table HWM cursor (no terminal `done`) | Done |
| OpenCode `part` table ingestion | Done |
| JSONL valid final record without newline | Done |
| Source generation starts at 1 (first replace = g2) | Done |
| StarTrace integrity marker once per session (`#head` cursor) | Done |
| Grok usage inherits aggregate reasoning/cache; full cumulative compare | Done |
| Verify: full raw scan, blob-ref reconcile, same-session tools, path confine | Improved |
| Verify: event/session parent + occurrence orphans hard-fail | Done |
| Codex/Pi/OpenClaw session identity (no global `default`) | Done |
| Hermes composite sessions+messages HWM | Done |
| OpenClaw both acp_replay + subagent_runs | Done |
| SQLite file fingerprint/generation on replace | Done |
| Rebuild: single IMMEDIATE transaction (rollback on failure) | Done |
| Turn session-boundary uses previous session id | Done |
| Branch: parent is not event id; default not dual-active with forks | Done |
| Blob verify: aes-gcm decrypt + zstd decode when possible; fail without key | Done |
| CI cargo-deny includes **advisories** (not only licenses/bans/sources) | Done |
| Verify: usage/file/turn/branch soft-ref orphans | Done |
| Grok tick scale documented as provisional in provider docs + metadata | Done |
| Legacy OpenCode/Hermes cursor: rescan unproven tables (no MAX skip) | Done |
| Tombstone suppresses emissions + re-deletes tools/edges/occurrences | Done |
| FTS deletes hard-fail; FTS↔docs↔tombstone reconciliation in verify | Done |
| Raw blob hash/size/compression identity vs catalog | Done |
| Cursor position vs last batch cursor_after.position | Done |
| Multi-model Grok: no aggregate inherit; session aggregate row | Done |
| StarTrace session meta incremental (`sid#meta` + updated_ts) | Done |
| Verify: tombstoned_graph_leaks + cursor/source generation match | Done |
| Test: tombstone blocks tool resurrection on reingest | Done |
| Verify: JSONL byte-range contiguity + cursor max_end | Done |
| Verify: SQLite HWM vs max raw `:rowid:` (+ StarTrace seq) | Done |

## Remaining before any RC claim

- Dual-table projection generations (transaction is current atomicity model)
- StarTrace fixtures from **pinned upstream binary**
- Sustained multi-day **live** dogfood + Joseph/independent RC approval
- Official confirmation of Grok `costUsdTicks` USD scale (still provisional)
- Branch protection enforced on GitHub

See `docs/release/RC_GATE.md` (NOT APPROVED). **Still REJECT for irreplaceable live archives until independent re-audit.**
