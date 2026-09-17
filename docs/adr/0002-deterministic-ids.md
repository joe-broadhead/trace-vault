# ADR 0002: Deterministic content-addressed identities

## Status
Accepted (M1)

## Decision
Stable IDs for raw records, sessions, and events are derived from canonical JSON of identity parts hashed with SHA-256 — never random for logical identity.

## Consequences
- Re-ingest is physically idempotent
- Batch size changes do not alter identities
