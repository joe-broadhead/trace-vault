# Vault directory

A vault is one directory, `~/.trace-vault` by default (`--vault`,
`TRACE_VAULT_DIR`). On Unix it is created with mode `0700`, and the files
holding evidence or keys are `0600`. Back up the whole directory, or use
`trace-vault backup`; see [Backup and restore](../guides/backup-and-restore.md).

## Files

| Path | Written by | What it is |
|---|---|---|
| `vault.sqlite3` (and `-wal`, `-shm`) | write commands | The database: source, raw, canonical and derived layers, the search index, tombstones, the audit log and configuration. Tables: [Data model](data-model.md). |
| `vault.lock` | write commands | An empty file that writers take an exclusive OS lock on. The kernel releases the lock when the process exits. Never delete it. |
| `blobs/<2 hex>/<sha256>` | ingest | Payloads larger than the inline threshold (64 KiB), named by the SHA-256 of their plaintext. With encryption on, the file holds AES-256-GCM ciphertext (`TV02`); a blob encrypted later by `encrypt-key --reencrypt` gets a `.tv02` suffix. |
| `snapshots/` | ingest | Temporary copies of native SQLite stores, and decoded dsh `.jsonl.zstd` logs, read during one pass and removed after it. A crash can leave one behind; the next pass removes it. They are plaintext. |
| `keys/master.key` | `encrypt-key` | The encryption key when it is kept inside the vault (the default). It travels with any copy of the directory. See [Encryption](../guides/encryption.md). |
| `enrollment.json` | `enroll --commit` | The enrollment policy: providers, extra and excluded roots, interval, the installed job, and the bootstrap state. |
| `enrollment-attempts.json` | `sync --enrolled` | When each provider with a `--provider-interval` was last attempted. |
| `supervisor.log`, `supervisor.log.1` | `enroll --commit`, `sync --enrolled` | One line per root of each enrolled pass, plus busy and rebuild-failure events. Rotated to `.1` at a fixed size. |

`unenroll` removes `enrollment.json`, `enrollment-attempts.json` and the
supervisor logs. Nothing else in the directory is removed by any command
except `gc` (unreferenced blob and temporary files) and `delete` (the blob
files of deleted records).

### Outside the vault

| Path | Written by |
|---|---|
| `<name>.pre-restore-<id>/`, beside the destination | `restore`, when it replaces an existing vault. Kept until you delete it. |
| `~/Library/LaunchAgents/com.trace-vault.sync.<id>.plist` (macOS) | `enroll --commit`; removed by `unenroll`. |
| `~/.config/systemd/user/trace-vault-sync-<id>.{service,timer}` (Linux) | `enroll --commit`; removed by `unenroll`. |
| A key file or keychain item | `encrypt-key --key-file` / `--keychain`. Never removed by trace-vault. |

`<id>` is the first 8 hex digits of the SHA-256 of the vault path.

## Configuration keys

Set with `trace-vault config --set <KEY> --value <VALUE>`; read with
`config --get <KEY>`, or list all with `config`.

| Key | Default | Meaning |
|---|---|---|
| `exclude_providers` | none | Providers to skip at discovery. A JSON array or a comma-separated list, matched case-insensitively. |
| `exclude_path_substrings` | none | Skip any path that contains one of these substrings (case-insensitive). A JSON array or a comma-separated list. |
| `index_sealed_payloads` | off | `true` or `1` puts the redacted text of encrypted records in the search index, in plaintext. Takes effect at the next `rebuild`. |

The vault also stores its own installation id (`install_uuid`) in this table.
Do not change it.

```sh
trace-vault config --set exclude_providers --value '["openclaw"]'
trace-vault config --set exclude_path_substrings --value '["/scratch/", "client-x"]'
```

The exclusions apply to `discover`, `ingest`, `sync`, `watch`, `enroll` and
`context-pack --refresh`. They do not remove anything already ingested; use
`delete` for that.
