# Operations runbook

## Daily / scheduled ingest
```sh
trace-vault --vault ~/.trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
trace-vault --vault ~/.trace-vault verify
```
Exit 0 = clean; 2 = incompleteness warnings (e.g. open tool call without result on live traces); 3 = integrity failure.

Open tool pairs (`tool_half_orphans`) are expected incompleteness for in-flight/abandoned agent tools. They are reported as notes but do **not** fail structural verify and do **not** block restore.

## Support bundle (no raw payloads)
```sh
trace-vault support-bundle --out /tmp/tv-support
```

## Encryption
```sh
# Key outside the vault (or --keychain on macOS; no flag = keys/master.key in the vault)
trace-vault encrypt-key --key-file ~/Keys/trace-vault.key
trace-vault encrypt-key --status       # source, fingerprint, leftover plaintext
trace-vault encrypt-key --reencrypt    # encrypt data written before encryption was enabled
# Already encrypted with keys/master.key? Move the same key out of the vault:
trace-vault encrypt-key --key-file ~/Keys/trace-vault.key
```
Back the key up separately: `backup` copies it only with `--include-key`. See
[Privacy](PRIVACY.md#encryption-boundary) for what is and is not encrypted.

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
- Stale lock after `kill -9`: ensure no process holds it, then `rm vault.lock`
- Cursor never advances past uncommitted batch (failed commits leave prior cursor)
- Qualification: `./scripts/fault-kill-harness.sh`

## Restore
- `restore` stages into a temp dir, runs a full-integrity `verify`, rebuilds and reprojects, then renames into place
- Corrupt backups fail without adopting the destination
- An existing destination is moved aside and kept (`<name>.pre-restore-<id>`), never deleted
- See [Disaster recovery](DISASTER_RECOVERY.md) for keys and encrypted vaults

## Soak (manual)
Run ingest on a timer for multi-day; watch `status` for raw/session growth and verify weekly.
