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
`--commit` only previews. `enroll --commit` ingests the resolved roots, then
writes the policy, and only then may install an optional external oneshot.
`enroll --commit --no-supervisor` writes the policy without a unit.
`enrollment` prints the policy. `unenroll` stops a recorded unit and deletes
the policy file, not the evidence. `sync --enrolled` ingests that set.

## See also

README.md, docs/providers/SUPPORT_MATRIX.md, docs/providers/HARNESS_PARITY.md, docs/release/STATUS.md
