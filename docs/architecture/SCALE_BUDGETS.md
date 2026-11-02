# Scale budgets (M4)

Measured in CI/debug on developer hardware; release claims must restate environment.

| Scenario | Budget |
|----------|--------|
| Ingest 2k small JSON records | < 30s debug |
| Rebuild derived for 2k events | < 30s debug |
| Search latency warm FTS | interactive |
| Vault dir mode | 0700 |
| DB/blob file mode | 0600 |

Adversarial: deep `../` paths rejected; a line over `max_record_bytes` (the adapter's declared limit by default) is hashed without buffering, quarantined as a stub over its byte range, and skipped; FTS query failures fall back to LIKE.
