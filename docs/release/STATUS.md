# Release status (honest)

**Status:** **alpha** — re-audit **code** items remediated on `7c04422+`; **not** public; **not** sole archive.  
**Repository:** remains **private**. Do not publish.  
**Re-audit:** `cd7009ce` / `2efb87f` REJECT code train closed; re-review `INDEPENDENT_REREVIEW_20e0dea.md` + reproject/status follow-ons.  
**Still open before private RC for live history / public:** soak ≥500/21d (JOE-1428) + Joseph approval (JOE-1449).  
**Evidence:** `REAUDIT_REJECT_2026-08-02.md`, `REAUDIT_REJECT_2efb87f.md`, `AUDIT_REMEDIATION_STATUS.md`, `INDEPENDENT_REREVIEW_20e0dea.md`, `BRANCH_PROTECTION.md`, `SOAK_PROGRESS.md`.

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
| Verify: first-span at byte 0 + all-generation range accounting | Done |
| Verify: SQLite middle-rowid gaps + empty-raw HWM fail | Done |
| Verify: continuous ingest batch cursor_before/after chain | Done |
| Verify: event content_hash == raw content_hash | Done |
| Verify: FTS title/body == search_docs redacted fields | Done |
| Verify: coordinate multi-hash conflicts flagged | Done |
| Fingerprint v2: size + mtime_ns + dev/inode + head/tail | Done |
| Structural JSON secret redaction (`{"password":…}`) | Done |
| delete_by_provenance: turns/branches/correlations + orphan blobs | Done |
| usage_totals: exclude model-null rows when session aggregate present | Done |
| OpenClaw HWM key `acp_replay` (legacy `acp` still accepted) | Done |
| Pi/Codex stateful file session context | Done |
| OpenCode part→message session resolve; fuller native row payloads | Done |
| Support-bundle config + audit secret redaction | Done |
| Temporary SQLite snapshot cleanup after each source | Done |
| Mutable SQLite HWM row-content sample (`#rs:` fingerprint) | Done |
| Source id from portable path (not absolute) | Done |
| Hermes native rows include rowid | Done |
| CLI/usage_totals surface pricing confidence + provisional notes | Done |
| SQLite HWM sample from **snapshot** only (not live path) | Done |
| JSONL cursor-boundary digest for append-only proof | Done |
| Blob delete outbox (commit then remove; retry on open) | Done |
| Cumulative usage per-component monotonic merge | Done |
| Verify: missing first SQLite rowid; StarTrace seq0 + meta raw | Done |
| search_docs vs redact(event.payload) check | Done |
| SQLite coords generation-qualified (`:gN`) | Done |
| Pi/Codex `#sess:` persisted on cursor fingerprint | Done |
| upsert_source reuses id by (install,provider,path) | Done |
| migrate: user_version before WAL pragma | Done |
| JSONL event sequence from byte offset | Done |
| Stale snapshot scavenger on ingest | Done |
| HWM multi-row sample window (last 32 rowids/table) | Done |
| Source observation manifests + verify raw_count floor | Done |
| Tool dual provenance (call/result raw id arrays in metadata) | Done |
| Turn derive excludes tombstoned/excluded raw | Done |
| Export: content-addressed id, ordered queries, raw payloads | Done |
| OpenCode unresolved parts quarantined (no synthetic session) | Done |
| Schema v4: formal manifests + blob_delete_outbox; contract 0.3.1 | Done |
| SQLite HWM verify generation-scoped (`:gN` only for active gen) | Done |
| HWM sample window 256 + first 8 rows; type-tagged cell hashes | Done |
| JSONL multi-window consumed-prefix digest (not only last 256) | Done |
| upsert_source returns authoritative id; pipeline rebinds | Done |
| Pi/Codex `#sess:` restored before fingerprint rebuild | Done |
| Blank JSONL lines emit accounted byte spans | Done |
| delete_by_provenance reports deletion_state; CLI exit 2/3 | Done |
| verify fails on pending blob outbox; JSONL payload↔native_json | Done |
| Manifest content-hash check + gen-scoped raw_count | Done |
| Full HWM sample when HWM≤8192; else first+stride+trail | Done |
| StarTrace coords generation-qualified (`:gN`) | Done |
| Manifests store coordinates_hash (+ coords when ≤2k) | Done |
| Discover walk depth 16 for deep Claude/Pi trees | Done |
| Redact regexes cached (OnceLock) for large verify | Done |
| Live dogfood Claude+Pi+Grok+OpenCode on this machine | Done (see dist/live-dogfood-report.json) |

## Live dogfood snapshot (this machine, disposable `/tmp` vault)

| Provider | Sources | Raw inserted | Errors |
|----------|---------|--------------|--------|
| claude-code | 669 | 120,999 | 0 |
| pi | 39 | 2,912 | 0 |
| grok | 8 | 8,092 | 0 |
| opencode | 1 | 213,483 | 0 |
| **totals** | **717** | **345,486** | **0** |

Sessions: 2,906 · Events: 330,106 · Blobs: 1,139 · Quarantine: 0 · schema v4 / contract 0.3.1  
Full `verify` on 345k raw remains multi-minute (raw re-hash); structural status + rebuild completed. Usage disclaimers apply (not invoice-grade).

## Remaining before any RC claim

- Dual-table projection generations (transaction is current atomicity model)
- StarTrace fixtures from **pinned upstream binary**
- Full re-projection of every canonical entity vs raw (partial checks only)
- Faster full-vault verify path (still O(raw) re-hash)
- Sustained multi-day **live** dogfood + Joseph/independent RC approval
- Official confirmation of Grok `costUsdTicks` USD scale (still provisional)
- Branch protection enforced on GitHub

See `docs/release/RC_GATE.md` (NOT APPROVED). **Still REJECT for irreplaceable live archives until independent re-audit.**
