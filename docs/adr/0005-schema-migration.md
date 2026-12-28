# ADR 0005 — Schema migration policy

## Decision
SQLite `PRAGMA user_version` migrations are strictly forward; newer schemas fail closed. At M1 the v0.1 schema supported upgrades 1→2→3.

## Consequences
- No silent downgrade
- Compatibility matrix documents supported user_versions
