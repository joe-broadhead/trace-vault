# ADR 0009 — Raw payload and blob policy

## Decision
Payloads under a size threshold store inline in SQLite; larger payloads promote to content-addressed blobs under `blobs/`. Hash is always of plaintext.

## Consequences
- Identity stable across encryption of blob bytes
- Backup must include sqlite + blobs sibling tree
