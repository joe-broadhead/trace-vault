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

- [ ] True kill-9 / disk-full fault matrix
- [ ] Live multi-day dogfood evidence
- [ ] Protected main + Actions SHA pins
- [ ] Dual independent rebuild bit-identity
- [ ] Cosign/sigstore or identity-backed signatures beyond local openssl
- [ ] Human independent review + Joseph sign-off

## Publication

**Forbidden** until Joseph explicitly re-opens a private RC gate after independent review.  
No automation may change visibility.
