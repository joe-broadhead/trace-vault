# Troubleshooting

Start with:

```sh
trace-vault doctor          # does the vault open, verify summary, search index size, adapters
trace-vault status          # counts, last run, newest data per provider
trace-vault verify          # 0 clean, 2 incompleteness, 3 integrity failure
```

To ask for help, see [Support](../contributing/support.md). Never attach a
vault, raw traces or real session data to an issue.

## The vault is busy (exit 75)

Another process is writing: usually `sync`, `watch` or the enrolled job.
Read commands (`status`, `verify`, `sessions`, `search`, `context-pack`
without `--refresh`) take no lock and still work.

1. Find the writer: `lsof ~/.trace-vault/vault.lock` or `pgrep -fl trace-vault`.
2. Let it finish, or stop it. The kernel releases the lock when the process
   exits, even after `kill -9`; there is never a stale lock to clean up.
3. Retry, or give the command longer: `--lock-timeout 60`.

Do **not** delete `vault.lock`. A new writer would lock a fresh file while the
old one is still writing, and two writers would run at once.

## `verify` exits 2

Incompleteness, not corruption. The usual causes:

- `tool_half_orphans`: a tool call without its result (or the reverse),
  because the agent was interrupted or the call is still running. Normal on
  live data.
- `handoff_origin_orphans`: a session was seeded from a Context Pack whose
  origin session is not in this vault.
- SQLite rows the agent deleted from its own store, below the vault's
  high-water mark.

None of these blocks a backup or a restore.

## `verify` exits 3

A hard integrity failure. `trace-vault --json verify` names it.

1. Stop writers, and take a backup: `trace-vault backup --out ~/Backups/tv-$(date +%Y%m%d)`.
2. If the notes are about the search index or derived tables, run
   `trace-vault rebuild` and verify again.
3. A missing or damaged blob is rewritten by ingesting the same source again,
   if it still exists.
4. Otherwise restore the last good backup to a new path, verify it, and
   compare. See [Backup and restore](backup-and-restore.md).
5. With encryption on, a missing or wrong key also fails verify: check
   `trace-vault encrypt-key --status` (it exits 3 in that case) and
   [Encryption](encryption.md).

If you can reproduce it with synthetic data, please report it.

## "nothing tracked yet"

`sync` and `watch` re-read the roots this vault tracks, and it tracks none.
Run `trace-vault ingest --root <dir>` (or `sync --root <dir>`) once. On a
vault you set up with `enroll --commit`, use `trace-vault sync --enrolled`:
enrolled roots are resolved from `enrollment.json`, not tracked.

## "walk root refused"

You pointed `--root` at your home directory, a directory that contains it, or
a mount point. Point it at a session directory such as `~/.claude/projects`.

## Files were skipped as `unrecognized`

`ingest` and `discover` print `unrecognized=N` for `.jsonl` and SQLite files
that no provider's rules claim. They are not ingested. If a provider's files
land there, check that the root is that provider's session directory
([how files are classified](../providers/SUPPORT_MATRIX.md#how-discovery-classifies-a-file)),
or force the adapter with `--provider <id>`. `--include-unrecognized` reads
them with the generic `reference` adapter instead.

## A source failed (exit 2 from `ingest` or `sync`)

The message on stderr names the source. The other sources were ingested. A
SQLite store that its agent was writing for more than 30 seconds is retried on
the next pass. A file the adapter cannot parse is quarantined line by line,
not dropped; `verify` and `status` count quarantined records.

## A search finds nothing

- The index is rebuilt after `ingest`, `sync` and `watch` only when something
  new was stored. Run `trace-vault rebuild` if you ingested with `--no-rebuild`
  or `context-pack --refresh`.
- Encrypted records are not indexed unless `index_sealed_payloads` is on.
- Secret-looking text is redacted before indexing, so you cannot search for it.

## A read command exits 75 after an upgrade

A vault written by an older trace-vault is upgraded once, by the first command
that opens it. That upgrade needs the writer lock, even for a read command, so
it can find the vault busy. Retry once the writer has finished; later reads
take no lock.

## A secret ended up in search, an export or a pack

1. Stop sharing the export or pack.
2. Find the record: `trace-vault search <words around it>`, then
   `trace-vault --json lineage <session>` for its `raw_record_id`.
3. `trace-vault delete --raw-record-id <id> --dry-run`, then without
   `--dry-run`. See [Deleting data](deleting-data.md).
4. Rotate the credential. Deleting it from the vault does not make it safe.
5. Delete exports, packs and backups that contain it yourself.

Redaction is pattern-based; treat the search index as sensitive.

## A downloaded release does not verify

Do not run it. Check the archive against the release's signed `SHA256SUMS` as
described in [Verifying a download](../getting-started/install.md#verifying-a-download),
and report a mismatch privately ([Security policy](../security/SECURITY.md)).

## You suspect trace-vault wrote to an agent's store

It should never do so: JSONL files are opened read-only and SQLite stores are
copied with the online backup API. Report it privately with the provider, its
version and the trace-vault version.
