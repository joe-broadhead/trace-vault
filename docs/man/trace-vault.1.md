# trace-vault(1) — local evidence vault for agent session traces

## Synopsis

`trace-vault [GLOBAL OPTIONS] <COMMAND> [OPTIONS]`

Run `trace-vault --help` or `trace-vault <COMMAND> --help` for every command
and flag.

## Global options

- `--vault PATH`: the vault directory. Default `~/.trace-vault`, or
  `TRACE_VAULT_DIR`.
- `--json`: pretty-printed JSON on stdout.
- `--ndjson`: newline-delimited JSON. Each line is one compact JSON value.
  A command that returns a list (`sessions`, `search`, `repositories`,
  `files`, `adapters`, `config`) prints one element per line. Any other
  command prints one line. Cannot be combined with `--json`.
- `--lock-timeout SECONDS`: how long a write command waits for another
  process to release `vault.lock`. Default 5. `0` tries once. When the wait
  runs out, the command exits 75.

## Reading and writing

Only one process writes to a vault at a time. A write command holds the
exclusive OS file lock `vault.lock` until it exits. The kernel releases that
lock when the process dies, including after `kill -9`. Never delete
`vault.lock`: a second writer could then lock a new file while the first one
is still writing.

These commands only read. They take no lock, so they work while `sync`,
`watch` or an enrolled job is writing. They see the last committed state:

`status`, `verify`, `doctor`, `discover`, `search`, `sessions`, `session`,
`lineage`, `repositories`, `files`, `usage`, `export`, `context-pack`
(without `--refresh`), `enroll` (preview), `enrollment`, `config` (without
`--set`), `tombstones` (without `--purge-expired`), and the `--dry-run` forms
of `rebuild`, `gc`, `retention` and `delete`.

Every other command that opens the vault writes, and waits up to
`--lock-timeout` for the lock.

A read command on a vault written by an older trace-vault upgrades the schema
once. That one open is a write, and waits for the lock.

`context-pack --refresh` ingests before it builds the pack. If that refresh
fails, or the vault stays busy for the whole `--lock-timeout`, it prints
`warn: refresh skipped: …` on stderr and builds the pack from the sessions
already in the vault.

## Exit codes

| Code | Meaning |
|---:|---|
| 0 | Success. |
| 1 | Error. The message on stderr says why. |
| 2 | Finished with warnings. `verify`: incompleteness only (for example open tool calls). `ingest`, `sync`, `watch --once`, `enroll --commit`: a source failed, or every source was skipped, or the derived rebuild failed. `delete`: the database rows are redacted, but removing a blob file is still pending or failed (`deletion_state` says which). |
| 3 | `verify` found a hard integrity failure, or `encrypt-key --status` found encryption on without a key matching the pinned fingerprint. |
| 4 | `conformance` found a failing adapter case. |
| 5 | `session` or `context-pack`: no session matched the selectors, including `<provider>:latest` when that provider has no ingested session. |
| 64 | Usage error: the command line did not parse. |
| 75 | Vault busy: another process held `vault.lock` for the whole `--lock-timeout`. Retry later, or raise `--lock-timeout`. |

`sync --enrolled` is the scheduled job, so it exits 0 when it finds the vault
busy. It logs `event=lock_busy`, and the next tick catches up.

## Environment

- `TRACE_VAULT_DIR`: default for `--vault`.
- `TRACE_VAULT_KEY_FILE`: encryption key file to use instead of
  `<vault>/keys/master.key`.
- `HOME`, then `USERPROFILE`: the home directory, used for the default vault
  path, for `enroll` and for `context-pack --refresh` provider roots.
- `HERMES_HOME`: an extra Hermes root for `enroll` and refresh.
- `HARNESS_RELAY_BOTS_DIR`: the harness-relay bot profiles directory, instead
  of `~/.harness-relay/bots`, for `enroll --include-bots`.

Test builds only: `TRACE_VAULT_INJECT_COMMIT_FAIL` and
`TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER` make batch commits fail. Only a build
with the `fault-inject` cargo feature reads them. Release builds ignore them.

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
  never deleted. Restoring onto the vault running the restore is refused, and
  a `DIR` whose writer holds its `vault.lock` is busy (exit 75); nothing is
  moved.
- `config --set index_sealed_payloads --value true` — index the redacted text
  of encrypted records in search (off by default).

See docs/adr/0012-encryption-at-rest.md.

## Enrollment

Installing the binary does nothing until `enroll --commit`. `enroll` without
`--commit` only previews. `enroll --commit` writes `enrollment.json` with
`bootstrap` `in_progress` before the pass, installs the optional external
oneshot unless `--no-supervisor` is set or the host is Windows, then ingests.
`bootstrap` becomes `complete` after that pass exits 0, or after the first
`sync --enrolled` without `--root` that exits 0. A killed pass leaves the
policy so `sync --enrolled` can resume. A file with no `bootstrap` field is
already complete. Each enrolled root is read only by its own provider. The
unit sets no log paths; `supervisor.log` in the vault records each pass. `--provider-interval provider=seconds` is optional
and repeatable (minimum 15). The unit still fires at `--interval-secs`.
`sync --enrolled` skips a listed provider until its own interval has elapsed.
That decision uses `enrollment-attempts.json` beside the vault and does not
open the vault. `enrollment` prints the policy. `unenroll` stops a recorded
unit and deletes the policy file, not the evidence.

## See also

README.md, docs/providers/SUPPORT_MATRIX.md, docs/providers/HARNESS_PARITY.md
