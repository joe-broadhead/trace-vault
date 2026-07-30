# Release gate — **NOT APPROVED** (alpha.2 remediation)

**Verdict:** previous v0.1.0-rc.1 candidate **rejected** by external audit.  
**Current tree:** alpha remediation; repository **must stay private**.

## Blockers addressed in this remediation train

| Blocker | Status |
|---------|--------|
| Cursor advances past failed batch | Fixed in `tv-ingest` pipeline |
| StarTrace wrong schema/hash/cursor | Rebuilt adapter + binary fixtures |
| Deletion resurrects via FTS rebuild | Redact + tombstone content_hash + filter rebuild |
| Verify too thin | Expanded engine (integrity, hashes, blobs, tombstone leaks) |
| Session ID not installation-scoped | Fixed |
| Tool call/result half discarded | UPSERT merge |
| Occurrences unused | Auto-emit on event |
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

## Publication

**Forbidden** until Joseph explicitly re-opens a private RC gate after independent review.  
No automation may change visibility.
