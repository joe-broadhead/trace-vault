# Scale budgets (M4)

Measured in CI/debug on developer hardware; release claims must restate environment.

| Scenario | Budget |
|----------|--------|
| Ingest 2k small JSON records | < 30s debug |
| Rebuild derived for 2k events | < 30s debug |
| Search latency warm FTS | interactive |
| Vault dir mode | 0700 |
| DB/blob file mode | 0600 |

Adversarial: deep `../` paths rejected; oversize lines fail per `max_record_bytes`.
Search quotes every query term as an FTS5 phrase, so punctuation such as
`foo-bar` or `src/main.rs` matches the words it contains. There is no LIKE
fallback: an FTS error is returned to the caller, never an empty result.
