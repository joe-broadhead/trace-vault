# ADR 0001: SQLite as the v0.1 canonical store

## Status
Accepted (M1)

## Decision
Use a single local SQLite database (`vault.sqlite3`) as the transactional store for source, raw, and canonical layers, with optional content-addressed blobs on the filesystem.

## Consequences
- Simple single-user local operation
- Transactional batch ingest with atomic cursors
- Online backup API for read-only SQLite source snapshots
