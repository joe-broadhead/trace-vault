# Security policy

## Reporting
Email the repository owner privately. Do not open public issues with exploit details.

## Supported versions
1.0.0 (repository private until public launch); security fixes land on `master`.

## Hardening checklist
- [x] Private filesystem modes
- [x] Optional AES-GCM blob encryption
- [x] Redacted FTS / support bundles
- [x] Path hostility checks
- [x] Tombstone deletion by provenance
- [x] `cargo deny` license config
- [x] No network/telemetry in product

## Key management
- Default key path: `$VAULT/keys/master.key` (mode 0600)
- Override: `TRACE_VAULT_KEY_FILE`
- Never commit keys; never store keys inside `blobs/`
