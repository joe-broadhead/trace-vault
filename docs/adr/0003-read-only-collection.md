# ADR 0003: Read-only collection

## Status
Accepted.

## Decision
Native JSONL is opened read-only. Native SQLite is opened read-only and copied with the online backup API, and ingest reads the copy. trace-vault never writes to a provider's store.

## Consequences
- A crash or retry cannot corrupt a source.
- Copies live under the vault's `snapshots/` directory for the length of one ingest pass and are removed afterwards.
