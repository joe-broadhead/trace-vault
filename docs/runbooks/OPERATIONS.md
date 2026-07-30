# Operations runbook

## Daily / scheduled ingest
```sh
trace-vault --vault ~/.trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault --vault ~/.trace-vault verify
```
Exit 0 = clean; 2 = warnings; 3 = integrity failure.

## Support bundle (no raw payloads)
```sh
trace-vault support-bundle --out /tmp/tv-support
```

## Encryption
```sh
trace-vault encrypt-key
export TRACE_VAULT_KEY_FILE=~/.trace-vault/keys/master.key
```

## Delete one observation
```sh
trace-vault delete --raw-record-id <id> --dry-run
trace-vault delete --raw-record-id <id>
```

## Backup / restore
```sh
trace-vault backup --out ~/Backups/trace-vault
trace-vault restore --from ~/Backups/trace-vault/vault-backup-....sqlite3 --to /tmp/tv-restored
```

## Crash / lock
- Only one writer: exclusive `vault.lock`
- Stale lock: ensure no process holds it; remove only if process is dead
- Cursor never advances past uncommitted batch

## Soak (manual)
Run ingest on a timer for multi-day; watch `status` for raw/session growth and verify weekly.
