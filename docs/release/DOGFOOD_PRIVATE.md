# Private dogfood qualification (JOE-1428)
Generated: `2026-08-01T12:07:27Z`  
Git: `046fac121b0f1290fbbe304595b382bf084bfa07`  
Package: `0.1.0-alpha.4`  

## Privacy

This report contains **no raw trace content**, session text, or absolute home paths.

## Providers (counts only)

| Provider | Sources | Observed | Inserted | Errors |
|---|---:|---:|---:|---:|
| claude-code | 669 | 120999 | 120999 | 0 |
| grok | 8 | 8092 | 8092 | 0 |
| opencode | 1 | 213483 | 213483 | 0 |
| pi | 39 | 2912 | 2912 | 0 |

## Verify summary (post HWM policy fix)

- ok: `True` (exit `2` incompleteness only)
- raw_count: `345486`
- raw_hash_mismatches: `0`
- integrity_check_ok: `True`
- sqlite_hwm_issues: `0` (hard)
- tool_half_orphans: `1`
- wall_seconds_approx: `907`

### Notes (operational)

- integrity: using quick_check on multi-GB vault
- incompleteness: OpenCode sparse middle rowids under HWM (source may delete/skip ids) — **not** hard fail
- incompleteness: tool_half_orphans=1

## Limitations

- Sustained 21-day / 500-run soak: use `scripts/live-dogfood-step.sh` + `docs/release/SOAK.md` — **in progress** (see `SOAK_PROGRESS.md`; launchd loaded; manual green step proven).
- Full TRACE_VAULT_FULL_INTEGRITY=1 not re-run (quick_check used for multi-GB DB).
- Package remains 0.1.0-alpha; not public RC.
- Providers without local stores (e.g. StarTrace journals) not live-ingested.
- Live vault full backup/restore deferred until external disk has ≥ vault size free (fixture drills green).

## Acceptance snapshot

- **native_source_mutation**: none observed (adapters read-only / snapshot)
- **unexplained_raw_gap**: none in rehash (raw_hash_mismatches=0); HWM density gaps explained in notes
- **privacy_canary**: verify/support paths do not emit raw payloads by default
- **critical_unresolved**: OpenCode HWM density hard-fails remain operator-visible

## Machine-readable

See `dist/private-dogfood-report.json` (gitignored if dist is ignored; copy retained under docs if needed).
