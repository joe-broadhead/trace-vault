# Scale budgets

Measured on developer hardware; release claims must restate environment. The
budget test asserts wall-clock time, so the default `cargo test` skips it. Run
it with `cargo test --release -p tv-store --test scale_budgets -- --ignored`.

| Scenario | Budget |
|----------|--------|
| Ingest 2k small JSON records | < 30s debug |
| Rebuild derived for 2k events | < 30s debug |
| Search latency warm FTS | interactive |
| Vault dir mode | 0700 |
| DB/blob file mode | 0600 |

Adversarial: deep `../` paths rejected; a line over `max_record_bytes` (the adapter's declared limit by default) is hashed without buffering, quarantined as a stub over its byte range, and skipped.
Search quotes every query term as an FTS5 phrase, so punctuation such as
`foo-bar` or `src/main.rs` matches the words it contains. There is no LIKE
fallback: an FTS error is returned to the caller, never an empty result.
