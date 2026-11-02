# ADR 0005: Schema migration policy

## Status
Accepted.

## Decision
The vault schema is versioned with SQLite `PRAGMA user_version`. Migrations are ordered, transactional and forward only; a shipped migration is never edited, and a change is a new migration. A vault with a newer `user_version` than the binary supports fails closed without being touched.

## Consequences
- No silent downgrade: an older binary refuses a newer vault.
- A write command upgrades an older vault in place. A read command that finds an older vault upgrades it once through a writer open ([ADR 0013](0013-lock-model.md)).
- The current version and the table list are in the [data model](../reference/data-model.md#versions-and-compatibility).
