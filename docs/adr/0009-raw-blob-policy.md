# ADR 0009: Raw payload and blob policy

## Status
Accepted.

## Decision
Payloads up to the inline threshold (64 KiB) are stored in SQLite. Larger payloads are stored as content-addressed blob files under `blobs/`, named by the SHA-256 of the plaintext. The hash is always of the plaintext.

## Consequences
- Identity does not change when blob bytes are encrypted ([ADR 0012](0012-encryption-at-rest.md)).
- A backup must include the database and the blob files.
- Blob writes are atomic (temporary file, fsync, rename), and an existing blob is checked before it is reused.
