# Privacy guide

## Representations

| Layer | Contents | Default protection |
|-------|----------|-------------------|
| Sealed raw | `raw_records`, blobs | Immutable; optional encryption of oversized records (below) |
| Canonical | sessions/events/tools | Metadata + provenance; not FTS |
| Searchable | FTS5 `body_redacted` | Heuristic redaction only; encrypted records excluded by default |
| Export | operator choice | Default without raw; `--include-raw` explicit |
| Support bundle | status/doctor | **No** raw payloads |

## Encryption boundary

`trace-vault encrypt-key` turns on AES-256-GCM encryption for **oversized
records**: records whose payload is above the inline threshold (64 KiB by
default) and is stored as a blob. For those records:

- the blob file is encrypted (`TV02` format, which names the key it needs);
- `vault.sqlite3` keeps **no plaintext copy**: no `native_json`, and the event
  payloads and tool output are stored sealed;
- they are **not** in the search index unless you opt in with
  `trace-vault config --set index_sealed_payloads --value true` (then the
  index holds their redacted text in plaintext; run `rebuild` after changing
  it);
- `verify`, `rebuild`, Context Packs, and `export --ndjson-events` decrypt them
  with the key.

What stays plaintext even with encryption on (see
[ADR 0012](../adr/0012-encryption-at-rest.md) for the full list):

- every record at or below the inline threshold, in full;
- canonical metadata: ids, timestamps, event types, session metadata such as
  the working directory, tool names, and content hashes (a content hash
  confirms a guessed record);
- derived projections: token counts, models, costs, touched file paths;
- SQLite snapshots under `$VAULT/snapshots/`;
- exports, Context Packs, and support bundles you write out.

Enabling encryption does not rewrite existing data. Run
`trace-vault encrypt-key --status` to see leftover plaintext and
`trace-vault encrypt-key --reencrypt` to encrypt it.

### Where the key lives

| Source | Command | Protects against |
|---|---|---|
| Key file outside the vault | `encrypt-key --key-file /abs/path` | Copies of the vault directory without the key file |
| macOS keychain | `encrypt-key --keychain` | Copies of the vault directory; the key is never a file |
| In-vault (default) | `encrypt-key` | Only copies of `vault.sqlite3`/`blobs/` that leave **without** `keys/`. Anyone who can read `$VAULT` can read the key. |

None of them protects against malware running as your user: it can read the
key file, and it can read the keychain item with `/usr/bin/security`.

To move the key of an already-encrypted vault out of `keys/`, run
`encrypt-key --key-file /abs/path` (or `--keychain`) again: the same key is
written there, checked, and removed from the vault. Back it up first.

- The key's fingerprint is pinned in the vault. A different key, from any
  source, is refused: trace-vault never mixes keys in one vault.
- `TRACE_VAULT_KEY_FILE=/path` replaces the configured source for one run (for
  example after moving the key). It must hold the same key;
  `encrypt-key --status` shows when it is in use.
- `backup` does not copy the key unless you pass `--include-key`; back the key
  up separately (password manager or offline media).
- Losing the key loses the encrypted records. Records below the threshold
  remain readable.

## Deletion scopes

| Scope | Covered by `delete` |
|-------|---------------------|
| Active vault raw/canonical/FTS | Yes (`--raw-record-id` or `--source-id`; soft exclude + tombstone) |
| Shared blobs | Only when no other raw record still points at the blob (an excluded record that kept its payload counts); outbox + `gc` |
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
  and restarts cursors (privacy-sensitive — operator intent required). It restores
  the body of **tombstoned** records only, through the same blob and encryption path
  as a first ingest; a quarantined record stays quarantined. Each lift writes a
  `force_rescan_lift` audit entry.

### Retention

`retention --older-than-days N` marks old **quarantined** records `excluded`
(`raw_excluded` in its report). It does not delete or tombstone anything: the
payload bytes and blobs stay in the vault and `verify` still checks them. Use
`delete` to remove them.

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
atomically before any file delete. A retry first re-checks that no raw record points
at the blob again; if one does, the deletion is cancelled and the blob kept.

## Integrity is corruption detection

Content hashes and Context Pack `integrity` are unkeyed SHA-256. They detect
corruption and accidental edits, not deliberate tampering: anyone who can
write the vault or a pack can recompute them.

## Operator hygiene

- Do not commit live vaults or real sessions
- Prefer redacted support bundles for bug reports
- Schedule ingest only against roots you trust
- Always prefer `--dry-run` on `delete` / `gc` / `retention` before applying
