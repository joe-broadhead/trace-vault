# ADR 0006: Redaction and encryption boundaries

## Status
Accepted. The encryption decision is **superseded by [ADR 0012](0012-encryption-at-rest.md)**; the redaction decisions stand.

## Decision
- Search (FTS) and support bundles use redacted projections only.
- Redaction is pattern-based and fails closed: if its rules cannot be loaded, text is withheld, not passed through.
- ~~Optional AES-256-GCM encrypts oversized blob files; small inline SQLite rows remain plaintext.~~ Superseded: ADR 0012 also removes the plaintext database copies of encrypted records and moves the key out of the vault.

## Consequences
- Operators must not treat the search index as secret-free.
- Context Packs carry a `redaction.policy`; consumers that need more than the default ask for `strict` ([contract](../contracts/context-pack.md#redaction)).
