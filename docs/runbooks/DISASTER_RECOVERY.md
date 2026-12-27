# Disaster recovery

## Full vault recovery

`backup` writes a self-contained Blood bundle directory containing `manifest.json`, `vault.sqlite3`, and `blobs/`. The `--out` destination directory must not already exist.

```sh
# 1. Backup (online; creates a new bundle directory)
trace-vault --vault ~/.trace-vault backup --out ~/Backups/tv-$(date +%Y%m%d)

# 2. Bundle layout:
#    ~/Backups/tv-YYYYMMDD/
#      manifest.json
#      vault.sqlite3
#      blobs/<hh>/<sha256>
#    (master.key is excluded unless --include-key-dangerously is passed.)

# 3. Restore to a new or empty location (set TRACE_VAULT_KEY_FILE for encrypted backups)
trace-vault --vault ~/.trace-vault restore \
  --from ~/Backups/tv-YYYYMMDD \
  --to /tmp/tv-restored

# 4. Verify
trace-vault --vault /tmp/tv-restored verify
trace-vault --vault /tmp/tv-restored rebuild
```

## Corrupt database

1. Stop writers.
2. Copy vault directory cold.
3. Attempt open + migrate; if fail, restore last good backup bundle.
4. Re-ingest from native sources (idempotent) into clean vault if needed.

## Disk full

1. Free space; check `status` for growth.
2. `gc --dry-run` then `gc` for unreferenced blobs.
3. `retention --older-than-days 90 --dry-run` for old quarantine.

## Schema upgrade failure

Newer binary required if `schema_version` (`user_version`) is ahead of build. Never force-downgrade `user_version`.
