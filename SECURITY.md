# Security policy

See the full policy and threat model under:

- [`docs/security/SECURITY.md`](docs/security/SECURITY.md) — reporting, supported versions
- [`docs/security/THREAT_MODEL.md`](docs/security/THREAT_MODEL.md) — trust boundaries and residual risks

## Reporting

Email the repository owner privately. Do not open public issues with exploit details or real vault traces.

## Honest encryption boundary (v0.1.0-rc.1)

Optional AES-GCM protects **oversized blob files on disk** when `encrypt-key` is enabled.  
Small inline `payload_json` rows in SQLite, metadata, and FTS remain unencrypted at rest.  
Redaction for search/support is heuristic, not a perfect secret scanner.
