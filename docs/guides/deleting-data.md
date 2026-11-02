# Deleting data

trace-vault deletes by **provenance**: you name the raw record, or the source
file, that evidence came from, and everything derived from it goes with it.
It never touches your agents' own files.

## What `delete` covers

| Scope | Covered |
|---|---|
| The vault's raw record, canonical rows and search index | Yes: the raw body is redacted, its events, tools, edges and occurrences are removed, and a tombstone is recorded. |
| Handoff seeds that embed the deleted origin | Yes: they are tombstoned and redacted in the same transaction. |
| Blob files | Yes, once no other record still points at the same blob. |
| The agent's native session files | **Never.** Delete those with the agent's own tools. |
| Backups, exports and Context Packs you already wrote out | **No.** Delete them yourself. |

## Delete

```sh
trace-vault sessions --limit 20                          # find the session and its source file
trace-vault --json lineage <session-id>                  # each event's raw_record_id
trace-vault delete --raw-record-id <id> --dry-run        # see what would go
trace-vault delete --raw-record-id <id>

trace-vault --json discover --root <dir>                 # each source file's id
trace-vault delete --source-id <source-id> --dry-run     # every record of one source file
```

`--dry-run` prints the plan: the events, tools, edges, occurrences and search
documents affected, an estimate of the payload bytes, the blob files that
would become unreferenced, and what is out of scope (the native path, exports,
backups).

The database changes commit in one transaction. Blob files are removed after
the commit, through an outbox: if removal fails or is interrupted, the next
write command retries it, after checking again that no record points at the
blob. Until then `delete` exits 2 and reports `deletion_state` as `pending`
or `failed`.

## Tombstones

A tombstone stops the same record coming back when its source is ingested
again, and stops `rebuild` from re-creating anything from it.

```sh
trace-vault delete --raw-record-id <id> --expires-in-days 30   # a tombstone that expires
trace-vault tombstones                                         # list them
trace-vault tombstones --purge-expired                         # remove expired ones
```

An expired tombstone no longer blocks the record.

### Lifting a tombstone

`ingest --force-rescan` resets the cursors of the sources it finds, reads them
from the start, and lifts the tombstone of every deleted record it observes
again, restoring its body through the same path as a first ingest (encrypted
again if encryption is on). Each lift is written to the audit log as
`force_rescan_lift`. Use it only when you mean to undo deletions. A
quarantined record stays quarantined.

## Retention

```sh
trace-vault retention --older-than-days 90 --dry-run
trace-vault retention --older-than-days 90
```

`retention` marks quarantined records older than the cutoff as `excluded`. It
deletes nothing and frees no space: the payloads and blobs stay, and `verify`
still checks them. Use `delete` to remove them.

## Not collecting something in the first place

Two vault settings skip sources at discovery, before anything is read:

```sh
trace-vault config --set exclude_providers --value '["openclaw"]'
trace-vault config --set exclude_path_substrings --value '["/client-x/", "/scratch/"]'
```

Both take a JSON array or a comma-separated list and match case-insensitively.
They apply to every later `discover`, `ingest`, `sync`, `watch`, `enroll` and
`context-pack --refresh`, and do not remove what is already in the vault. With
enrollment you can also leave out a whole root: `enroll --commit --exclude-root <DIR>`.
