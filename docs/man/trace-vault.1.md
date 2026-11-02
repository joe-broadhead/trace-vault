# trace-vault(1) — private agent evidence vault (v1.0.0)

## Synopsis

`trace-vault [GLOBAL] <COMMAND>`

## Global options

- `--vault PATH` — vault directory (default `~/.trace-vault`, env `TRACE_VAULT_DIR`)
- `--json` — structured JSON output
- `--ndjson` — compact JSON object line

## Notes

Run `trace-vault --help` for the current command surface and README's CLI
cheatsheet for exit codes.

Not a sole archive of native provider stores. See `docs/release/V1_SOLE_ARCHIVE_DECISION.md`.

## Encryption, backup, restore

- `encrypt-key [--key-file PATH | --keychain [--keychain-service S] [--keychain-account A]]`
  enables encryption of oversized records. Without a flag the key is
  `keys/master.key` inside the vault. `--status` shows the source, fingerprint,
  and leftover plaintext (exit 3 when the key is missing or does not match).
  `--reencrypt [--dry-run]` encrypts data written before encryption was enabled.
  On an already-encrypted vault, `--key-file`/`--keychain` moves the existing
  key there (and removes `keys/master.key` when moving out of the vault).
- `TRACE_VAULT_KEY_FILE` — load the key from this file instead of the
  configured source. It must match the vault's pinned key fingerprint.
- `backup --out DIR [--include-key]` — the key is copied only with
  `--include-key`; otherwise a warning reminds you to back it up separately.
- `restore --from FILE --to DIR` — an existing `DIR` is moved aside and kept,
  never deleted. Restoring onto the vault running the restore is refused.
- `config --set index_sealed_payloads --value true` — index the redacted text
  of encrypted records in search (off by default).

See docs/adr/0012-encryption-at-rest.md.

## Enrollment

Installing the binary does nothing until `enroll --commit`. `enroll` without
`--commit` only previews. `enroll --commit` writes `enrollment.json` with
`bootstrap` `in_progress` before the pass, installs the optional external
oneshot unless `--no-supervisor` is set or the host is Windows, then ingests.
`bootstrap` becomes `complete` only after that pass exits 0. A killed pass
leaves the policy so `sync --enrolled` can resume. A file with no `bootstrap`
field is already complete. `--provider-interval provider=seconds` is optional
and repeatable (minimum 15). The unit still fires at `--interval-secs`.
`sync --enrolled` skips a listed provider until its own interval has elapsed.
That decision uses `enrollment-attempts.json` beside the vault and does not
open the vault. `enrollment` prints the policy. `unenroll` stops a recorded
unit and deletes the policy file, not the evidence.

## See also

README.md, docs/providers/SUPPORT_MATRIX.md, docs/providers/HARNESS_PARITY.md, docs/release/STATUS.md
