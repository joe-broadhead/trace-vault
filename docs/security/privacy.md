# Privacy

Agent sessions hold prompts, source code, file paths, command output and,
often, credentials. trace-vault keeps a copy of them on your machine. This page
says where that copy lives, what protects it, and what can leave it.

## Nothing leaves on its own

trace-vault makes no network connections, sends no telemetry, and has no
server or account. Data leaves the vault only when you write it out: a
backup, an export, a Context Pack or a support bundle.

## Where each kind of data lives

| Layer | Contents | Protection |
|---|---|---|
| Raw | `raw_records` and `blob` files: the exact bytes read, with hashes and coordinates | Owner-only file modes. Optional encryption of records over 64 KiB ([Encryption](../guides/encryption.md)). Changed only by `delete`, `retention`, `ingest --force-rescan` and `encrypt-key --reencrypt`, all audited. |
| Canonical | Sessions, events, tool executions, edges | Owner-only file modes. Event payloads of encrypted records are sealed; metadata stays plaintext. |
| Derived | Turns, usage, file effects, repositories, the search index | The search index holds text after pattern-based redaction. Encrypted records are left out unless `index_sealed_payloads` is on. |
| Temporary | SQLite snapshots under `$VAULT/snapshots/` | Plaintext, owner-only, removed at the end of each ingest pass. |

On Unix the vault directory is mode `0700` and its database, blob, key, log and
policy files are `0600`. Windows gets no special permissions.

## What you can write out

| Output | Default | Contains |
|---|---|---|
| `backup` | Key not included | The whole vault. Encrypted records stay encrypted; everything else is as plaintext as in the vault. `--include-key` adds the key. |
| `export` | No raw payloads | Sessions, event metadata, correlations and turns. `--include-raw` adds raw payloads; `--ndjson-events` writes redacted event payloads. |
| `context-pack` | `--redaction default` | Turn text from the chosen sessions, after redaction. Tool output only with `--include-tool-output`. |
| `support-bundle` | Always redacted | Status, a verify summary, configuration with secret-looking values masked, recent audit entries. No payloads. |

Every file trace-vault writes out is created owner-only. Once written, it is
yours to protect and to delete: `delete` does not reach backups, exports or
packs.

## Redaction

Redaction runs before text enters the search index and before it leaves in a
Context Pack, a redacted export or a support bundle. It masks known credential
formats: private keys, credentialed URLs, `Authorization` and `Bearer` values,
cookies, vendor token formats (Anthropic, OpenAI, GitHub, GitLab, AWS, Google,
xAI, Hugging Face, Stripe, Slack and others), JWTs, secret-looking JSON keys
in any case style, and `key=value` forms. Rules also run inside JSON string
values. If the rules cannot be loaded, every text is withheld rather than
passed through unredacted. Context Packs can also use `strict`,
which masks random-looking tokens with no known prefix.

It is pattern-based. A secret with no recognisable shape can get through, so
treat the search index and anything you export as sensitive, and prefer
`--redaction strict` for a pack you send to another vendor's model.

## Deleting

See [Deleting data](../guides/deleting-data.md): deletion by provenance,
tombstones, retention and exclusions. Native agent stores are never modified.

## Good habits

- Do not commit a vault, a backup or real sessions to a repository.
- Use a support bundle, not the vault, when you report a bug, and read it
  before you share it.
- Point trace-vault only at session directories you mean to collect, and use
  `exclude_path_substrings` for projects you never want copied.
- Run `delete`, `gc` and `retention` with `--dry-run` first.
