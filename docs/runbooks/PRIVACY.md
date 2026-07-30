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

| Scope | Covered by `delete --raw-record-id` |
|-------|--------------------------------------|
| Active vault raw/canonical/FTS | Yes (soft exclude + tombstone) |
| Blobs GC | Separate `gc` when unreferenced |
| Native provider stores | **Never** |
| Prior backups/exports | **Not** automatic |

## Operator hygiene

- Do not commit live vaults or real sessions
- Prefer redacted support bundles for bug reports
- Schedule ingest only against roots you trust
