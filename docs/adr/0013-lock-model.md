# ADR 0013: One writer, bounded wait, lock-free readers

## Status

Accepted. Supersedes the lock statement of [ADR 0008](0008-no-daemon.md)
("multi-process safety via exclusive vault.lock").

## Context

Every open of a vault used to take an exclusive, non-blocking lock on
`vault.lock`, including read-only commands. A `sync --enrolled` run (seconds to
minutes, every 60 s) therefore made `context-pack`, `sessions` and `search`
fail outright, and a cross-harness handoff fell back to a degraded seed. The
recovery advice, "delete `vault.lock`", was itself unsafe: a new writer locks a
fresh file while the old one is still writing.

## Decision

- **Writers** take an exclusive OS file lock (`flock`) on `vault.lock`. A
  second writer polls for it, with back-off, for up to `--lock-timeout`
  seconds (default 5; `0` tries once), then fails with a distinct busy error
  that the CLI maps to exit **75** (`EX_TEMPFAIL`). The kernel releases the
  lock when its holder exits, including after `kill -9`, so there is no stale
  lock and `vault.lock` is never deleted.
- **Readers** take no lock. They open SQLite read-only (`query_only`) and,
  through WAL, see the last committed state while a writer is mid-batch. A
  reader never migrates the schema and never drains the blob-delete outbox.
- A read on a vault with an **older** schema is upgraded once through a writer
  open (which waits like any writer), then read. A **newer** schema fails
  closed for readers and writers alike.
- **Scheduled and best-effort callers** degrade instead of failing:
  `sync --enrolled` exits 0 and logs `lock_busy`; `watch` skips the pass;
  `context-pack --refresh` warns and builds the pack from data already
  ingested.
- A command is a reader or a writer by what it does, not by its name: the
  `--dry-run` forms of `delete`, `gc`, `retention`, `rebuild` and
  `encrypt-key --reencrypt` are readers. The list is in the
  [CLI reference](../reference/cli.md#reading-and-writing).

## Consequences

- A long ingest never blocks a Context Pack, a search or `verify`.
- Writers still serialise: one can delay another by up to `--lock-timeout`,
  and callers can tell "busy, retry" (75) from a failure (1).
- Readers can see a vault between two batches of one ingest run. Each batch is
  atomic with its cursor, so that state is consistent, but it may be
  incomplete; `verify` reports what it finds.
- Restore opens no vault but its staged copy. It takes the writer lock of an
  existing destination only, and moves nothing when the destination is busy.
