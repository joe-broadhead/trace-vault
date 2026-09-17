# Disaster recovery

## Full vault recovery

```sh
# 1. Backup (online)
trace-vault --vault ~/.trace-vault backup --out ~/Backups/trace-vault

# 2. Note backup id from output; sibling blobs-<id>/ is required

# 3. Restore to new location
trace-vault --vault ~/.trace-vault restore \
  --from ~/Backups/trace-vault/vault-backup-<id>.sqlite3 \
  --to /tmp/tv-restored

# 4. Verify
trace-vault --vault /tmp/tv-restored verify
trace-vault --vault /tmp/tv-restored rebuild
```

## Corrupt database

1. Stop writers.
2. Copy vault directory cold.
3. Attempt open + migrate; if fail, restore last good backup.
4. Re-ingest from native sources (idempotent) into clean vault if needed.

## Disk full

1. Free space; check `status` for growth.
2. `gc --dry-run` then `gc` for unreferenced blobs.
3. `retention --older-than-days 90 --dry-run` for old quarantine.

## Schema upgrade failure

Newer binary required if `user_version` ahead of build. Never force-downgrade `user_version`.
