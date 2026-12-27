# trace-vault(1) — private agent evidence vault (Blood `0.0.25` edition)

## Synopsis

`trace-vault [GLOBAL] <COMMAND>`

Built with Blood `0.0.25` over a thin `< 1,000`-LOC C shim (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`) via `make build` → `./tv/trace-vault`. Zero `.Net` capability and zero network symbols (`make seal`). Historical Rust `1.0.0` is preserved on branch `rust-archive` (tag `rust-archive-9431342`).

## Global options

- `--vault PATH` — vault directory (default `~/.trace-vault`, env `TRACE_VAULT_DIR`)
- `--json` — structured JSON output
- `--ndjson` — compact JSON object line

## Notable commands

- `banner` — print the CLI banner
- `encrypt-key [--migrate]` — enable OpenSSL `EVP` `TV02` (`aes-256-gcm-v2`, `encryption_scope = "full"`) encryption at rest on a fresh vault, or migrate an existing unencrypted vault with `--migrate`
- `rebuild [--dry-run] [--allow-plaintext-fts]` — rebuild derived layers atomically; encrypted vaults keep `search_docs`/`search_fts`/`turns.summary` empty unless `--allow-plaintext-fts` is explicitly passed
- `verify [--fast] [--strict]` — 10-invariant verification (exit `0` ok, `2` incomplete/warnings, `3` hard fail or `--strict` warnings)

Run `./tv/trace-vault --help` for the full command surface.

Not a sole archive of native provider stores. See [`docs/release/V1_SOLE_ARCHIVE_DECISION.md`](../release/V1_SOLE_ARCHIVE_DECISION.md).

## Enrollment

Installing the binary does nothing until `enroll --commit`. `enroll` without
`--commit` only previews. `enroll --commit` writes `enrollment.json` with
`bootstrap` `in_progress` before the pass, generates and installs the optional
external oneshot service (`launchd` plist on macOS, `systemd` user unit on Linux)
unless `--no-supervisor` is set, then ingests. `bootstrap` becomes `complete`
only after that pass exits `0`. A killed pass leaves the policy so
`sync --enrolled` can resume. A file with no `bootstrap` field is already
complete. `--provider-interval provider=seconds` is optional and repeatable
(minimum `15`). The unit still fires at `--interval-secs`. `sync --enrolled`
throttles each listed provider until its own interval has elapsed using
`enrollment-attempts.json` beside the vault without opening the vault for a
skipped provider. `enrollment` prints the policy. `unenroll` stops a recorded
unit and deletes the policy file, not the evidence.

## See also

[`docs/providers/SUPPORT_MATRIX.md`](../providers/SUPPORT_MATRIX.md), [`docs/providers/HARNESS_PARITY.md`](../providers/HARNESS_PARITY.md), [`docs/security/SECURITY.md`](../security/SECURITY.md), [`docs/release/STATUS.md`](../release/STATUS.md)
