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
4. If blob missing after restore, ensure the backup bundle directory contains `manifest.json`, `vault.sqlite3`, and `blobs/`.

## IR-4 — Stuck vault.lock

1. Ensure no other `trace-vault` process: `pgrep -fl trace-vault`.
2. Only if process is dead: remove `~/.trace-vault/vault.lock`.
3. Re-open with `status` / `verify`.

## IR-5 — Encryption key loss

1. For vaults encrypted with `TV02` (`encryption_scope = "full"`), raw payloads, event bodies, and redacted FTS (unless `--allow-plaintext-fts` was enabled) are unrecoverable without the master key. Operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite.
2. Document key escrow outside the vault (password manager). No key recovery backdoor.
3. For unencrypted legacy vaults migrating to encryption, use `trace-vault encrypt-key --migrate` only after taking a verified backup and escrowing the new key.

## IR-6 — Compromised dependency / release artifact

1. Run `make ci` (C shim LOC `< 1,000`, strict `-Werror`, `blood check --all-errors`, native + `ASan + UBSan` tests, `--strip-blame` release build, `make seal` zero-network check) and `./scripts/check_action_pins.sh`.
2. Re-verify archive `.sha256` and `.sig` from `scripts/sign-release.sh`.
3. Rebuild from a known-good tag (Blood `0.0.25`, zero third-party Blood deps; system libraries documented in `THIRD_PARTY_NOTICES.md`) and revoke prior artifact hashes in release notes.

## IR-7 — Retention / GC mistake

1. Tombstones preserve exclusion audit; raw may be soft-excluded not wiped.
2. Restore from backup if hard loss of blobs.
3. Prefer `--dry-run` on `gc` / `retention` / `delete`.

## Severity

| Sev | Example | Response |
|-----|---------|----------|
| P0 | Widespread data loss, source mutation | Stop ingest, backup, escalate to repository maintainer |
| P1 | Verify fail, key compromise | Same-day fix + regression fixture |
| P2 | Single-provider parse bug | Adapter patch + fixture |
