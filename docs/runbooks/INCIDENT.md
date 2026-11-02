# Incident response playbooks

All playbooks assume **native sources are never modified**. Collect redacted support bundles only.

## IR-1 — Suspected secret in FTS / logs / export

1. Stop further exports/sharing.
2. `trace-vault support-bundle --out /tmp/tv-ir` (confirm no `payload_json`).
3. Identify sessions via `search` keywords (redacted) + `sessions`.
4. `delete --raw-record-id <id> --dry-run` then delete; `rebuild`.
5. Rotate any exposed credentials outside the vault.
6. Note: redaction is heuristic — treat FTS as potentially sensitive.

## IR-2 — Suspected native source mutation by vault

1. Confirm process args (should never open native DB read-write).
2. Check native tool integrity / backups independently.
3. File bug with support bundle + adapter version; do **not** attach real traces publicly.

## IR-3 — Integrity / hash failure (`verify` exit 3)

1. `trace-vault verify --json` capture report.
2. `backup --out ~/Backups/tv-$(date +%Y%m%d)`.
3. Attempt `rebuild`; if still failing, restore backup to new path and compare.
4. If blob missing after restore, ensure backup included `blobs-<id>/` sibling.

## IR-4 — Vault busy (exit 75)

1. Another process holds `vault.lock`, usually `sync`, `watch` or the enrolled job. Read commands (`status`, `verify`, `sessions`, `context-pack`) still work.
2. Find the holder: `lsof ~/.trace-vault/vault.lock`, or `pgrep -fl trace-vault`.
3. Let it finish, or stop it. The kernel releases the lock when the process exits, even after `kill -9`.
4. Do **not** delete `vault.lock`. A new writer would lock a fresh file while the old holder is still writing.
5. Retry the command, or raise `--lock-timeout`.

## IR-5 — Encryption key loss

1. Records at or below the inline threshold remain readable.
2. Encrypted (oversized) records — raw bytes, event payloads, tool output — are unrecoverable without the key backup. Re-ingest them from the native stores if those still exist.
3. Document key escrow outside the vault (password manager). No key recovery backdoor.
4. Never point `TRACE_VAULT_KEY_FILE` at a new key to "unlock" the vault: a key that does not match the pinned fingerprint is refused.

## IR-6 — Compromised dependency / release artifact

1. `cargo deny check` / re-run CI.
2. Re-verify the archive against the release's cosign-signed `SHA256SUMS`
   (see `docs/development/release.md`, "Verifying a download").
3. Rebuild from known-good tag; revoke prior artifact hashes in release notes.

## IR-7 — Retention / GC mistake

1. Tombstones preserve exclusion audit; raw may be soft-excluded not wiped.
2. Restore from backup if hard loss of blobs.
3. Prefer `--dry-run` on `gc` / `retention` / `delete`.

## Severity

| Sev | Example | Response |
|-----|---------|----------|
| P0 | Widespread data loss, source mutation | Stop ingest, backup, escalate to the maintainers |
| P1 | Verify fail, key compromise | Same-day fix + regression fixture |
| P2 | Single-provider parse bug | Adapter patch + fixture |
