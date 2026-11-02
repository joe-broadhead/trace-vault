# Backup and restore

## Back up the encryption key first

If `trace-vault encrypt-key --status` says `enabled=true`, a backup is useless
without the key, and `backup` does **not** copy the key unless you ask.

- `encrypt-key --status` prints where the key is (a file, the keychain, or
  `keys/master.key` inside the vault) and its fingerprint.
- Keep a copy of the key apart from the backups (a password manager or offline
  media), with its fingerprint written next to it.
- Or pass `backup --include-key`, which writes the key to `keys-<id>/master.key`
  beside the backup. Anyone who can read that backup can then decrypt it.

## Back up

```sh
trace-vault backup --out ~/Backups/trace-vault
```

`backup` uses SQLite's online backup, so it is safe while you work; it takes
the vault's writer lock while it runs. It writes, for a new `<id>` each time:

| File | Contents |
|---|---|
| `vault-backup-<id>.sqlite3` | The database. |
| `vault-backup-<id>.manifest.json` | The database size, the blob file list, the schema and contract versions, and the key source, fingerprint and whether the key was included. |
| `blobs-<id>/` | The blob files. Required for a restore. |
| `keys-<id>/master.key` | Only with `--include-key`. |

Everything is written owner-only. Copying the whole vault directory while no
writer is running is also a valid backup.

## Restore

```sh
trace-vault restore \
  --from ~/Backups/trace-vault/vault-backup-<id>.sqlite3 \
  --to ~/.trace-vault-restored
trace-vault --vault ~/.trace-vault-restored verify
```

`restore` runs from the vault named by `--vault` (the default
`~/.trace-vault`). It opens that vault for writing, so it waits for a running
`sync`, and creates it if it does not exist. The restored vault goes to `--to`.

What `restore` does:

1. Copies the backup into a staging directory next to `--to`.
2. Runs a full-integrity `verify`, rebuilds the derived projections, and
   re-reads the raw records through their adapters to check that they produce
   the same canonical rows. Any failure stops here, and `--to` is untouched.
3. If `--to` already exists, moves it aside to `<name>.pre-restore-<id>` (with
   its `keys/`) and keeps it. Delete it yourself once the restored vault
   verifies.
4. Moves the staged vault into place.

It refuses a `--to` that is the vault running the restore, contains it, or is
inside it: use a different `--vault`, or restore to a new path and swap the
directories yourself. It exits 75 when another process (a running `sync`, an
enrolled job) holds the lock of an existing `--to`; nothing is moved.

### Encrypted vaults

- Key in a file or the keychain: the restored vault reads it from there.
  Nothing is copied.
- Key inside the vault: `restore` copies the key whose fingerprint matches the
  backup, from `keys-<id>/` beside the backup, the vault being replaced, or the
  vault running the restore. If none matches it stops and says so. Put the key
  back as `<dest>/keys/master.key`, or point `TRACE_VAULT_KEY_FILE` at it, and
  run the restore again.

## Other recoveries

### `verify` reports a damaged or missing blob

`verify` exits 3 with `blob_missing` or `blob_hash_mismatches`. Ingesting the
same content again rewrites a damaged blob, if the agent's file still exists;
otherwise restore a backup.

### The database will not open

1. Stop anything that writes to the vault (`unenroll`, or stop `watch`).
2. Copy the vault directory somewhere safe.
3. Restore the last good backup to a new path and `verify` it.
4. If there is no backup, ingest the agents' files again into a new vault.
   Ingest is idempotent, so roots read twice store nothing twice.

### Disk full

1. Free some space; `status` shows what grew.
2. `gc --dry-run`, then `gc`, removes unreferenced blobs and temporary files
   left by interrupted writes.
3. `retention` only marks old quarantined records excluded and frees nothing.
   Use `delete` to remove records ([Deleting data](deleting-data.md)).

### "Schema is newer than this build"

The vault was written by a newer trace-vault. Install that version or later.
Never lower the vault's `user_version` by hand.
