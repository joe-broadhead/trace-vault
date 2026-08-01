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

## Verify summary

- ok: `False`
- raw_count: `345486`
- raw_hash_mismatches: `0`
- integrity_check_ok: `True`
- sqlite_hwm_issues: `2`
- tool_half_orphans: `1`
- wall_seconds_approx: `922`

### Notes (operational)

- integrity: using quick_check (page_count=1650521; set TRACE_VAULT_FULL_INTEGRITY=1 for full integrity_check)
- sqlite_hwm source=src_ac64d62b4d1795fe020afa1b6d498495 table=message: missing middle rowids (have 33746 of hwm=33750)
- sqlite_hwm source=src_ac64d62b4d1795fe020afa1b6d498495 table=part: missing middle rowids (have 172060 of hwm=172065)
- sqlite_hwm_issues=2
- incompleteness: tool_half_orphans=1 (open tool call/result pair — not structural corruption)

## Limitations

- Sustained 21-day / 500-run soak not completed in this checkpoint (single-machine multi-provider ingest + one full verify).
- OpenCode HWM density: verify reports 2 sqlite_hwm_issues (missing middle rowids) — treated as hard integrity findings, not silent success.
- Full TRACE_VAULT_FULL_INTEGRITY=1 not re-run (quick_check used for multi-GB DB).
- Package remains 0.1.0-alpha; not public RC.
- Providers without local stores (e.g. StarTrace journals) not live-ingested.

## Acceptance snapshot

- **native_source_mutation**: none observed (adapters read-only / snapshot)
- **unexplained_raw_gap**: none in rehash (raw_hash_mismatches=0); HWM density gaps explained in notes
- **privacy_canary**: verify/support paths do not emit raw payloads by default
- **critical_unresolved**: OpenCode HWM density hard-fails remain operator-visible

## Machine-readable

See `dist/private-dogfood-report.json` (gitignored if dist is ignored; copy retained under docs if needed).
