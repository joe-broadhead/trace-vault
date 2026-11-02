# Disaster recovery

## Back up the encryption key first

If `trace-vault encrypt-key --status` reports `enabled=true`, a backup is useless
without the key, and `backup` does **not** copy the key unless you ask.

- Find the key: `trace-vault encrypt-key --status` prints its source (file,
  keychain, or `keys/master.key` inside the vault) and its fingerprint.
- Store a copy of the key separately from the backups (password manager or
  offline media). Record the fingerprint next to it.
- Alternatively `backup --include-key` writes the key to `keys-<id>/master.key`
  beside the backup. Anyone who can read that backup can then decrypt it.

## Full vault recovery

```sh
# 1. Backup (online). Prints a warning if the key is not included.
trace-vault --vault ~/.trace-vault backup --out ~/Backups/trace-vault

# 2. Note backup id from output; the sibling blobs-<id>/ (and keys-<id>/ when
#    --include-key was used) is required

# 3. Restore. Run it from a vault other than the destination (here the live one
#    restores into a new path).
trace-vault --vault ~/.trace-vault restore \
  --from ~/Backups/trace-vault/vault-backup-<id>.sqlite3 \
  --to /tmp/tv-restored

# 4. Verify
trace-vault --vault /tmp/tv-restored verify
trace-vault --vault /tmp/tv-restored rebuild
```

What `restore` does:

- Stages the backup, runs a full-integrity `verify`, rebuilds, and compares a
  canonical reproject before adopting anything. A failure leaves the
  destination untouched.
- If `--to` already exists, it is **moved aside and kept** as
  `<name>.pre-restore-<id>` next to it (with its `keys/`), never deleted. The
  output names it; delete it yourself once the restored vault verifies.
- Refuses when `--to` is the vault running the restore (or contains it, or is
  inside it). Use a different `--vault`, or restore to a new path.
- Exits 75 (busy) when a writer, such as a running `sync`, holds the
  `vault.lock` of an existing `--to`. Nothing is moved; stop the writer (or
  wait for it) and run the restore again.
- For a vault encrypted with an in-vault key, copies the key whose fingerprint
  matches the backup from `keys-<id>/` beside the backup, the destination being
  replaced, or the vault running the restore. If none matches, restore stops
  and tells you so; put the key back as `<dest>/keys/master.key` from your key
  backup, or point `TRACE_VAULT_KEY_FILE` at it.
- A key file or keychain source is read from where it already is; nothing is
  copied.

## Corrupt database

1. Stop writers.
2. Copy vault directory cold.
3. Attempt open + migrate; if fail, restore last good backup.
4. Re-ingest from native sources (idempotent) into clean vault if needed.

## Damaged or missing blob

`verify` reports `blob_missing` or `blob_hash_mismatches`. Re-ingesting the same
content rewrites a damaged blob; otherwise restore the backup.

## Disk full

1. Free space; check `status` for growth.
2. `gc --dry-run` then `gc` for unreferenced blobs and temp files left by
   interrupted writes.
3. `retention --older-than-days 90 --dry-run` for old quarantine. Retention only
   excludes those records; it frees no space. Use `delete` to remove them.

## Schema upgrade failure

Newer binary required if `user_version` ahead of build. Never force-downgrade `user_version`.
