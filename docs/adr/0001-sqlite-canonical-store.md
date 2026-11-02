# ADR 0001: SQLite as the canonical store

## Status
Accepted.

## Decision
Use a single local SQLite database (`vault.sqlite3`) as the transactional store for the source, raw, canonical and derived layers, with content-addressed blob files beside it for large payloads ([ADR 0009](0009-raw-blob-policy.md)).

## Consequences
- Simple single-user local operation, backed up with ordinary tools or `trace-vault backup`.
- Batches commit transactionally together with their cursors.
- Native SQLite sources are read from copies made with SQLite's online backup API ([ADR 0003](0003-read-only-collection.md)).
