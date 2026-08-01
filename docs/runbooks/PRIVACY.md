# Privacy guide

## Representations

| Layer | Contents | Default protection |
|-------|----------|-------------------|
| Sealed raw | `raw_records`, blobs | Immutable; optional AES-GCM on oversized blobs |
| Canonical | sessions/events/tools | Metadata + provenance; not FTS |
| Searchable | FTS5 `body_redacted` | Heuristic redaction only |
| Export | operator choice | Default without raw; `--include-raw` explicit |
| Support bundle | status/doctor | **No** raw payloads |

## Encryption boundary

- `encrypt-key` enables at-rest encryption for **blob files**
- Inline SQLite rows, FTS, and most metadata stay plaintext
- Key path: `TRACE_VAULT_KEY_FILE` or `$VAULT/keys/master.key` (0600)
- Loss of key ⇒ loss of encrypted blobs

## Deletion scopes

| Scope | Covered by `delete` |
|-------|---------------------|
| Active vault raw/canonical/FTS | Yes (`--raw-record-id` or `--source-id`; soft exclude + tombstone) |
| Shared blobs | Only when no non-excluded raw still references the hash (outbox + `gc`) |
| Native provider stores | **Never** |
| Prior backups/exports | **Not** automatic |

### Dry-run plan fields

`delete --dry-run` (JSON) lists: events/tools/edges/occurrences, search_docs/FTS counts,
payload byte estimate, orphan blob candidates (hash/path/size), and `out_of_scope`
(native path, exports, unmanaged backups).

### Tombstones and reappearance

- After delete, re-ingest of the same provenance stays excluded (anti-resurrection).
- Optional `--expires-in-days N` stores `expires_at` on the tombstone; after expiry the
  tombstone is inactive (`tombstones --purge-expired` cleans rows).
- Explicit override: `ingest --force-rescan` lifts tombstones for re-observed raw ids
  and restarts cursors (privacy-sensitive — operator intent required).

### Pre-ingest exclusions

Vault config keys (JSON array or comma-separated):

- `exclude_providers` — skip provider at discovery
- `exclude_path_substrings` — skip paths containing substring (case-insensitive)

```bash
trace-vault config --set exclude_providers --value '["openclaw"]'
trace-vault config --set exclude_path_substrings --value '["/tmp/scratch"]'
```

### Crash / half-deletion

Blob file removal is post-commit via `blob_delete_outbox` (`pending_delete` → remove →
drop catalog, or `failed` with retry on next vault open). SQLite redaction commits
atomically before any file delete.

## Operator hygiene

- Do not commit live vaults or real sessions
- Prefer redacted support bundles for bug reports
- Schedule ingest only against roots you trust
- Always prefer `--dry-run` on `delete` / `gc` / `retention` before applying
