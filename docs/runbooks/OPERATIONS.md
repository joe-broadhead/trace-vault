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
trace-vault encrypt-key             # fresh vault (encryption_scope = "full")
trace-vault encrypt-key --migrate   # existing unencrypted vault
export TRACE_VAULT_KEY_FILE=~/.trace-vault/keys/master.key
```
`TV02` (`encryption_scope = "full"`) encrypts raw and event payloads and leaves FTS/summary tables empty unless `--allow-plaintext-fts` is passed; operational metadata remains plaintext in SQLite.

## Delete one observation
```sh
trace-vault delete --raw-record-id <id> --dry-run
trace-vault delete --raw-record-id <id>
```

## Backup / restore
```sh
# Creates a bundle directory containing manifest.json, vault.sqlite3, and blobs/
# (--out must not already exist; master.key is excluded unless --include-key-dangerously)
trace-vault backup --out ~/Backups/tv-$(date +%Y%m%d)
trace-vault restore --from ~/Backups/tv-YYYYMMDD --to /tmp/tv-restored
```

## Crash / lock
- Only one writer: exclusive `vault.lock`
- Stale lock after `kill -9`: ensure no process holds it, then `rm vault.lock`
- Cursor never advances past uncommitted batch (failed commits leave prior cursor)
- Qualification: `./scripts/fault-kill-harness.sh`

## Restore
- `restore` validates `manifest.json`, `vault.sqlite3`, every blob's size and SHA-256, and key fingerprint (when encrypted), stages into a temp dir, runs `verify`, then atomically renames into place
- Corrupt or incomplete backups fail without adopting the destination

## Soak (manual)
Run ingest on a timer for multi-day; watch `status` for raw/session growth and verify weekly.
