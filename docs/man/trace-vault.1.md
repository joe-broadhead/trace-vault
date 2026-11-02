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

README.md, docs/providers/SUPPORT_MATRIX.md, docs/providers/HARNESS_PARITY.md, docs/release/STATUS.md
