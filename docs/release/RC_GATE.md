# Release gate — **PRIVATE ENGINEERING ONLY** (alpha.4)

**Verdict (amended 2026-08-02):** mechanical packaging/fixture drills may pass; **private RC nomination of audited head `cd7009ce…` is REJECTED** for live/irreplaceable histories (see `REAUDIT_REJECT_2026-08-02.md`, `RC_GATE_RESULT.md`).  
**Public publication / open-source / product-sole-archive:** **REJECT**.  
**Current tree:** private alpha (`0.1.0-alpha.4`); repository **must stay private**.

## Blockers addressed in this remediation train

| Blocker | Status |
|---------|--------|
| Cursor advances past failed batch | Fixed in `tv-ingest` pipeline |
| StarTrace wrong schema/hash/cursor | Rebuilt adapter + binary fixtures |
| Deletion resurrects via FTS rebuild | Redact + tombstone + filter rebuild + orphan blob drop |
| Verify too thin | Expanded (ranges, HWM gaps, batch chain, event↔raw hash, FTS content) |
| Session ID not installation-scoped | Fixed |
| Tool call/result half discarded | UPSERT merge; open half = incompleteness |
| Occurrences unused | Auto-emit on event |
| Source fingerprint weak | v2: size + mtime_ns + dev/inode + head/tail |
| JSON secrets indexed | Structural JSON key redaction + free-text patterns |
| False Done on JOE-1447/1449 | Reopened; STATUS.md says alpha |

## Still open before **public** RC re-nomination

- [x] Kill-9 process harness + deterministic inject faults (cursor safe)
- [x] Actions pinned by SHA
- [x] Dual build compare job (identity best-effort)
- [x] Atomic restore staging + verify-before-adopt
- [x] Fixture accounting script
- [x] Structured independent review (`INDEPENDENT_REVIEW.md`) — private accept
- [x] Private RC package build + drills + soak fixtures
- [ ] Live multi-day dogfood on real provider homes (launchd started; 500/21d in progress)
- [ ] Protected main enabled in GitHub settings (Joseph)
- [ ] Cosign/sigstore public-trust signatures (openssl private ok for alpha)
- [ ] Joseph explicit public publication sign-off
- [ ] Full canonical re-projection vs raw evidence (partial: search_docs↔payload)
- [x] Mutable SQLite HWM multi-row sample from **snapshot** (window=32)
- [x] Source observation manifests + verify raw_count floor
- [x] JSONL cursor-boundary digest on append
- [x] Blob delete outbox (post-commit remove + drain on open)
- [x] Cumulative usage monotonic field merge
- [x] Tool dual provenance ids; tombstone-aware turn derive
- [x] Deterministic export id + include_raw payloads
- [x] Support-bundle config secret redaction
- [x] Temporary SQLite snapshot cleanup + scavenger
- [x] Portable-path source identity with path-keyed upsert reuse
- [x] user_version check before mutating WAL pragma

## Publication

**Forbidden** until Joseph explicitly re-opens a private RC gate after independent review.  
No automation may change visibility.
