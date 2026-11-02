# ADR 0002: Deterministic content-addressed identities

## Status
Accepted.

## Decision
Stable ids for raw records, sessions, events and derived rows are derived from the canonical JSON of their identity parts, hashed with SHA-256. Logical identity is never random. (The per-vault installation id is the one random id; it is stored once and never changes.)

## Consequences
- Re-ingest is idempotent: the same record gets the same id.
- Batch size does not change identities.
- Derived projections rebuild byte for byte.
