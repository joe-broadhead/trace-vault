# ADR 0003: Read-only collection

## Status
Accepted (M1)

## Decision
Native JSONL is opened read-only; native SQLite is snapshotted via online backup. trace-vault never mutates provider stores.

## Consequences
- Crash/retry cannot corrupt sources
- Snapshot files live under the vault `snapshots/` directory
