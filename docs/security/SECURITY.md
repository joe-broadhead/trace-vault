# Security policy

## Reporting
Email the repository owner privately. Do not open public issues with exploit details.

## Supported versions
1.0.0 (repository private until public launch); security fixes land on `master`.

## Hardening checklist
- [x] Private filesystem modes
- [x] Optional AES-GCM encryption of oversized records (no plaintext copy in the database)
- [x] Redacted FTS / support bundles
- [x] Path hostility checks
- [x] Tombstone deletion by provenance
- [x] `cargo deny` license config
- [x] No network/telemetry in product

## Key management
- Sources: a key file outside the vault (`encrypt-key --key-file`), the macOS keychain (`encrypt-key --keychain`), or `$VAULT/keys/master.key` (default, mode 0600; protects only copies that leave without `keys/`)
- The key fingerprint is pinned in the vault; a mismatched key fails closed
- Override for one run: `TRACE_VAULT_KEY_FILE` (fingerprint-checked, shown by `encrypt-key --status`)
- `backup` copies the key only with `--include-key`; back it up separately
- Never commit keys; never store keys inside `blobs/`
- Content hashes are unkeyed SHA-256: corruption detection, not tamper evidence
- Details: [ADR 0012](../adr/0012-encryption-at-rest.md)
