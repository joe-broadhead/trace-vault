# Encryption

Encryption at rest is optional and off by default. With it on, every
**oversized record** (a payload larger than the 64 KiB inline threshold, stored
as a blob) is encrypted with AES-256-GCM and leaves no plaintext copy in
`vault.sqlite3`. Everything else stays plaintext. The design and its limits
are in [ADR 0012](../adr/0012-encryption-at-rest.md); what it protects against
is in the [threat model](../security/THREAT_MODEL.md).

## What is and is not encrypted

| Encrypted | Plaintext |
|---|---|
| Blob files of oversized records (`TV02` format, which names the key it needs) | Every record at or below 64 KiB, in full |
| Their raw payload in the database (`native_json` is dropped; `payload_json` is a pointer) | Canonical metadata: ids, timestamps, event types, session metadata such as the working directory, tool names, content hashes |
| Their event payloads and tool output in the database (stored sealed) | Derived projections: turn structure, token counts, models, costs, touched file paths |
| | The search index (encrypted records are left out of it unless you opt in) |
| | Temporary SQLite snapshots during an ingest pass |
| | Exports, Context Packs, support bundles and backups taken before encryption |

A content hash is the SHA-256 of the plaintext, so it can confirm a guess at
a record's content.

## Choose where the key lives

| Source | Command | Protects against |
|---|---|---|
| A key file outside the vault | `encrypt-key --key-file /abs/path` | Copies of the vault directory (backups, sync folders, disk images) without that file. |
| The macOS login keychain | `encrypt-key --keychain` | Copies of the vault directory. The key is never a file. |
| Inside the vault (default) | `encrypt-key` | Only copies of `vault.sqlite3` and `blobs/` that leave **without** `keys/`. Anyone who can read the vault can read the key. |

None of them protects against malware running as your user: it can read the
key file, and it can read the keychain item with `/usr/bin/security` without a
prompt. Prefer a key file or the keychain; the in-vault key exists so that
encryption can be turned on without any setup.

## Turn it on

```sh
trace-vault encrypt-key --key-file ~/Keys/trace-vault.key   # or: --keychain
trace-vault encrypt-key --status       # source, fingerprint, leftover plaintext
```

An existing key file is adopted; otherwise a new random key is written with
mode `0600`. The key's fingerprint is pinned in the vault, and every later
load is checked against it: a different key, from any source, fails closed.

## Encrypt what was there before

Turning encryption on does not touch existing data. Blobs and database copies
written earlier stay plaintext; `encrypt-key --status` and `verify` report
them.

```sh
trace-vault encrypt-key --reencrypt --dry-run    # what would change
trace-vault encrypt-key --reencrypt
```

`--reencrypt` encrypts each plaintext blob (new file, catalog switch in one
transaction, then the old file is removed), seals the database copies, zeroes
freed database pages, and truncates the WAL. Filesystem remnants of the old
plaintext, and backups taken before, are not affected.

## Move the key out of the vault

On a vault already encrypted with the in-vault key, run the same command with
a new source:

```sh
trace-vault encrypt-key --key-file ~/Keys/trace-vault.key    # or: --keychain
```

The same key is written to the new place, read back, checked against the
pinned fingerprint, recorded, and then removed from `keys/master.key`. A key
moved away from a file or the keychain is left there for you to delete. Back
the key up before you move it.

## Override the key for one run

`TRACE_VAULT_KEY_FILE=/path/to/key` makes one process load the key from that
file instead of the configured source, for example after restoring onto a new
machine. It must hold the same key: a key that does not match the pinned
fingerprint is refused, and `encrypt-key --status` reports when the override
is in use.

## Searching encrypted records

Encrypted records are not in the search index by default. To index them:

```sh
trace-vault config --set index_sealed_payloads --value true
trace-vault rebuild
```

The index then holds their redacted text in plaintext.

## Backups and key loss

- `backup` copies the key only with `--include-key`. Otherwise back the key up
  yourself, for example in a password manager, with its fingerprint. See
  [Backup and restore](backup-and-restore.md#back-up-the-encryption-key-first).
- Losing the key loses the encrypted records: their raw bytes, event payloads
  and tool output. Records at or below 64 KiB stay readable, and you can
  ingest the agents' files again if they still exist.
- There is no recovery key. Pointing `TRACE_VAULT_KEY_FILE` at a new key does
  not unlock the vault; it is refused.

## Integrity is not authentication

Content hashes and Context Pack `integrity` are unkeyed SHA-256. They detect
corruption and accidental edits, not deliberate tampering: anyone who can
write the vault can recompute them. AES-GCM authenticates ciphertext only
against someone who does not have the key.
