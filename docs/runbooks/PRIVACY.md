# Privacy guide

## Representations

| Layer | Contents | Default protection |
|-------|----------|-------------------|
| Sealed raw | `raw_records`, `blobs/<hh>/<sha256>` | Immutable; when encrypted (`TV02`), `raw_records.native_json = NULL` and raw payloads live in `TV02`-encrypted blobs |
| Canonical | `sessions`, `events`, `tool_executions`, `occurrences` | When encrypted (`TV02`), `events.payload_json` holds a `blob_ref` pointer to an encrypted blob; operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite |
| Searchable | `search_docs`, `search_fts`, `turns.summary` | Heuristic redaction when unencrypted; empty by default when encrypted unless `rebuild --allow-plaintext-fts` is passed |
| Export | operator choice | Redacted by default; `--include-raw` explicit |
| Support bundle | status/doctor diagnostics | **No** raw payloads |

## Encryption boundary (`TV02` / `aes-256-gcm-v2`)

- `encrypt-key` enables at-rest encryption on a fresh vault; `encrypt-key --migrate` migrates an existing unencrypted vault in place. Both set `encryption_scope = "full"`.
- Full encryption eliminates plaintext **payloads and FTS** (`raw_records.native_json = NULL`, encrypted event blobs under `blobs/<hh>/<sha256>`, and empty `search_docs`, `search_fts`, and `turns.summary` unless `--allow-plaintext-fts` is explicitly passed to `rebuild` or `encrypt-key --migrate`).
- Operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite.
- Key path: `TRACE_VAULT_KEY_FILE` or `$VAULT/keys/master.key` (`0600`, `O_NOFOLLOW`, raw 32-byte keys accepted verbatim before whitespace trimming for 64-hex keys).
- Loss of key ⇒ loss of all `TV02`-encrypted payloads.

## Deletion scopes

| Scope | Covered by `delete` |
|-------|---------------------|
| Active vault raw/canonical/FTS | Yes (`--raw-record-id` or `--source-id`; transitive `handoff` cascade, tombstone, dual-provenance `occurrences` safety, FTS5 `optimize`, `VACUUM`, `wal_checkpoint(TRUNCATE)`) |
| Shared blobs | Only when no surviving `raw_records` or `events` row references the hash (`blobs` row deleted in-transaction and unlinked via `blob_delete_outbox`) |
| Native provider stores | **Never** |
| Prior backups/exports | **Not** automatic |

### Dry-run plan fields

`delete --dry-run --json` returns:

- `kind` — `"raw_record"` or `"source_object"`
- `target` — target ID passed via `--raw-record-id` or `--source-id`
- `dry_run` — `true`
- `raw_records` — directly matched raw record count
- `cascaded` — additional raw records cascaded via `handoff` edges

Text output reports `delete: raw_records=<n> cascaded=<n>`.

### Tombstones and reappearance

- After `delete`, re-ingest of the same provenance stays excluded (anti-resurrection).
- Optional `--expires-in-days N` stores `expires_at` in `provenance_json` on the tombstone; `tombstones --purge-expired` removes expired rows.
- `ingest --force-rescan` restarts cursors and re-scans sources, and does **not** lift tombstones.

### Pre-ingest exclusions

Blood `0.0.25` filters sources at discovery and ingest time via CLI flags (on `discover`, `ingest`, `sync`, `watch`, and `enroll`):

- `--provider <name>` — allowlist specific provider(s) (repeatable)
- `--exclude-root <dir>` — skip a directory subtree after `realpath` confinement (repeatable)

```bash
trace-vault --vault ~/.trace-vault ingest \
  --root ~/.claude --root ~/.codex \
  --exclude-root ~/.codex/scratch
```

`config --get` / `config --set` stores arbitrary key/value entries in `vault_config` and does not apply discovery exclusion rules.

### Crash / half-deletion

Blob file removal is post-commit via `blob_delete_outbox` (`pending` → unlink via `openat`+`unlinkat` and drop row, or `failed` with `last_error` surfaced as `outbox_failed` in `verify`). Pending rows are retried on the next vault open. SQLite deletions, tombstones, and `blobs` row removals commit atomically before any file unlink.

## Operator hygiene

- Do not commit live vaults or real sessions
- Prefer redacted support bundles for bug reports
- Schedule ingest only against roots you trust
- Always prefer `--dry-run` on `delete` / `gc` / `retention` before applying
