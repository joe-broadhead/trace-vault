# ADR 0006 — Redaction and encryption boundaries

**Status:** the encryption half is superseded by
[ADR 0012](0012-encryption-at-rest.md). The redaction decisions stand.

## Decision
- Search/FTS and support bundles use redacted projections only
- Optional AES-256-GCM encrypts **oversized blob files** when `encrypt-key` is enabled (superseded: ADR 0012 also removes the plaintext database copies of those records)
- Small inline SQLite payload rows remain plaintext at rest (documented residual)

## Consequences
- Operators must not treat FTS as secret-safe
- Key loss loses encrypted blobs only (superseded: see ADR 0012)
