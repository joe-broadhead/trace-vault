# Release gate — **NOT APPROVED** (alpha.4 remediation)

**Verdict:** prior RC candidates and subsequent alpha re-audits remain **REJECT** for irreplaceable histories.  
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

## Still open before RC re-nomination

- [x] Kill-9 process harness + deterministic inject faults (cursor safe)
- [x] Actions pinned by SHA
- [x] Dual build compare job (identity best-effort)
- [x] Atomic restore staging + verify-before-adopt
- [x] Fixture accounting script
- [ ] Live multi-day dogfood on real provider homes
- [ ] Protected main enabled in GitHub settings (Joseph)
- [ ] Cosign/sigstore public-trust signatures (openssl private ok for alpha)
- [ ] Human independent review + Joseph sign-off
- [ ] Full canonical re-projection vs raw evidence
- [x] Mutable SQLite HWM-row content sample (max-row; not full 1..=HWM scan)
- [x] Support-bundle config secret redaction
- [x] Temporary SQLite snapshot cleanup
- [x] Portable-path source identity

## Publication

**Forbidden** until Joseph explicitly re-opens a private RC gate after independent review.  
No automation may change visibility.
