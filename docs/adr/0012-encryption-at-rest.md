# ADR 0012: Encryption at rest for oversized records

## Status

Accepted. Supersedes the encryption half of
[ADR 0006](0006-redaction-encryption.md); the redaction decisions in ADR 0006
stand.

## Context

ADR 0006 encrypted only the blob files. The same records were also stored in
plaintext in `vault.sqlite3` (`raw_records.native_json`, `events.payload_json`,
`tool_executions.metadata_json`), and the key sat in `$VAULT/keys/master.key`.
`TRACE_VAULT_KEY_FILE` silently replaced that key, so one vault could end up
split across two keys, and restore over an existing root deleted the key.

## Decision

### Scope

Encryption covers **blob-promoted records**: records whose payload is larger
than the inline threshold (64 KiB by default). With encryption enabled, such a
record keeps no plaintext copy in `vault.sqlite3`:

| Column | Stored value |
|---|---|
| `raw_records.payload_json` | blob pointer (`compression: "aes-gcm"`) |
| `raw_records.native_json` | `NULL` |
| `events.payload_json` | sealed stub, `payload_sealed = 1` |
| `tool_executions.metadata_json` | sealed stub, `metadata_sealed = 1` |

A sealed event payload is a pointer, `{"tv_sealed":{"v":1,"from":"raw"}}`,
when the payload is exactly the raw record's JSON: it opens the blob named by
the event's content hash. Otherwise the stub holds the payload as ciphertext,
`{"tv_sealed":{"v":1,"ct":"<base64 TV02 envelope>"}}`. A sealed tool row keeps
its raw-record provenance arrays (`call_raw_record_ids`,
`result_raw_record_ids`, `raw_record_ids`) in clear text so deletion by
provenance can still find it. The sealed flag columns, not the shape of the
stored text, decide whether a row is sealed: a native payload that happens to
look like a stub is plaintext.

### Readers

Every reader opens sealed rows through the key: `verify`, `rebuild` (turns,
usage, file effects), Context Packs, `export --ndjson-events`, and the
reproject compare used by `restore`. `verify` decrypts every sealed row; a
sealed JSONL event payload must equal its raw record, and an encrypted SQLite
raw record must decrypt to a typed row object (`sealed_payload_issues`, a hard
failure). A missing or mismatched key fails closed.

### Search

Sealed records are **not indexed** by default. The vault config key
`index_sealed_payloads=true` opts in; `search_docs` and `search_fts` then hold
the heuristically redacted text of those records, in plaintext. Changing it
takes effect at the next `rebuild`.

### Blob format

`TV02 || key_id[8] || nonce[12] || AES-256-GCM ciphertext+tag`, with the
12-byte header bound as associated data. The `key_id` is the first 8 bytes of
the key fingerprint, so a blob names the key it needs. `TV01` blobs
(`TV01 || nonce || ciphertext`, no key id) are still read. Blob identity is the
SHA-256 of the plaintext (ADR 0009).

Blob writes are atomic: temp file, fsync, rename, fsync the directory. When a
blob already exists it is decoded and checked (size and hash) before it is
reused; a damaged file is rewritten. Its recorded encoding is reused, so a
plaintext blob written before encryption is recorded as plaintext.

### Keys

The fingerprint is `SHA-256("trace-vault key fingerprint v1\0" || key)`. It is
pinned in `encryption_meta` when encryption is enabled, and every key load is
checked against it. A vault enabled before fingerprints existed pins the first
key that decrypts one of its blobs.

Key sources (`trace-vault encrypt-key`):

- `--key-file PATH`: a file at an absolute path outside the vault (adopted if
  it exists, otherwise created 0600).
- `--keychain`: a macOS login-keychain generic password (service
  `trace-vault`, account defaulting to the vault path), read and written by
  running `/usr/bin/security` with an argument vector, never a shell.
- default: `$VAULT/keys/master.key`.

On a vault that is already encrypted, `--key-file` or `--keychain` moves the
existing key: it is written to the new source, read back, checked against the
pin, recorded, and then removed from `keys/master.key` (a key moved from a file
or the keychain is left there for the operator to delete).

`TRACE_VAULT_KEY_FILE` replaces the configured source for one process. It is
fingerprint-checked like any other source and reported by
`encrypt-key --status`.

### Mixed vaults

Enabling encryption does not touch existing data. Plaintext blobs and the
database copies of records ingested earlier stay plaintext; `verify` and
`encrypt-key --status` report them. `encrypt-key --reencrypt` encrypts those
blobs (new file, catalog switch in one transaction, then the plaintext file is
removed), seals the database copies, zeroes freed pages (`secure_delete`), and
truncates the WAL.

### Backup and restore

`backup` copies the key only with `--include-key` and otherwise warns that the
key must be backed up separately. `restore` never deletes the tree it
replaces: it is moved aside and kept. A vault encrypted with an in-vault key
gets the key that matches its pin, copied from the backup, the replaced tree,
or the vault named by `--vault` (only its key file is read). The library's
`restore_from_with_reproject`, which runs from an open vault, refuses to
restore onto that vault.

### Integrity

All content hashes, including Context Pack `integrity`, are unkeyed SHA-256.
They detect corruption and accidental edits. They are not tamper evidence:
anyone who can write the vault can recompute them. AES-GCM authenticates
ciphertext only against someone without the key.

## What stays plaintext

- Records at or below the inline threshold, in full.
- Canonical metadata of sealed records: ids, timestamps, event and native
  types, session metadata (for example working directory and branch), tool
  names and statuses, edge evidence, and content hashes. A content hash is the
  SHA-256 of the plaintext, so it confirms a guessed record.
- Projections derived from sealed payloads: turn structure, token counts,
  models, costs, and touched file paths.
- Search text of sealed records when `index_sealed_payloads` is on.
- Temporary SQLite snapshots of native stores under `$VAULT/snapshots/`,
  for the length of one ingest pass.
- Anything the operator writes out: exports, Context Packs, support bundles.
- Backups taken before encryption was enabled, and filesystem remnants of
  overwritten plaintext.

## Threat model

- **Protected:** copies of `vault.sqlite3` and `blobs/` (backups, sync folders,
  disk images) against anyone without the key, when the key is kept outside
  the vault.
- **In-vault key:** protects only copies that leave without `keys/`. It gives
  nothing against anyone who can read `$VAULT`.
- **Keychain:** `/usr/bin/security` creates the item and is on its access
  list, so any process running as the user can read it with the same tool
  without a prompt. The key also passes once through the argument list of
  `/usr/bin/security` when it is created. The keychain keeps the key out of
  file copies; it does not stop malware running as the user.
- **Not protected:** a process running as the user or as root while the key is
  available, and the native provider stores.

## Consequences

- Losing the key loses the oversized records (raw bytes, event payloads, tool
  output). Records below the threshold remain readable.
- Encrypted records are not searchable unless the operator opts in.
- Reading a sealed row costs a decrypt.
