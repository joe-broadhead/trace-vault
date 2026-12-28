# ADR 0006 — Redaction and encryption boundaries

## Decision
- Search/FTS and support bundles use redacted projections only
- Optional AES-256-GCM encrypts **oversized blob files** when `encrypt-key` is enabled
- Small inline SQLite payload rows remain plaintext at rest (documented residual)

## Consequences
- Operators must not treat FTS as secret-safe
- Key loss loses encrypted blobs only
