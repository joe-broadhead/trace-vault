# trace-vault(1) — local-first lossless agent trace warehouse

## Synopsis

`trace-vault [GLOBAL] <COMMAND>`

## Global options

- `--vault PATH` — vault directory (default `~/.trace-vault`, env `TRACE_VAULT_DIR`)
- `--json` — structured JSON output
- `--ndjson` — compact JSON object line

## Commands

init, config, discover, ingest, status, verify, doctor, rebuild, search, sessions, session, lineage, repositories, files, usage, export, backup, restore, gc, retention, adapters, conformance, completions, support-bundle, encrypt-key, delete, tombstones

## Exit codes

- 0 success
- 1 operational error
- 2 ingest completed with warnings
- 3 verify failed
- 4 conformance failed
- 5 not found

## See also

README.md, docs/providers/SUPPORT_MATRIX.md
