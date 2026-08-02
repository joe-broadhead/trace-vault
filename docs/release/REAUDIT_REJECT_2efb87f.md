# Static re-audit REJECT of `2efb87f` / code tip `20e0dea` — remediation log

**Auditor verdict:** REJECT private RC / live irreplaceable / sole archive / public.  
**Follow-on tip (this train):** closes P0-1…P0-4 + selected P1s from that re-audit.

## P0 disposition (remediation)

| ID | Finding | Fix |
|----|---------|-----|
| P0-1 | Manifests cursor-bounded / provisional self-certify | Independent inventory of **all** snapshot tables + `content_set_hash`; `provisional=true` hard-fails verify/restore |
| P0-2 | Mutable sample above 100k | Full hash of **every** native row ≤ HWM (no stride); full sha256 not 16-char prefix |
| P0-3 | Restore rebuild_derived only | **Closed:** `tv_ingest::reproject_compare` re-runs adapters (JSONL normalize + SQLite live re-read when path exists; sealed native_json hash gate otherwise); CLI restore uses `restore_from_with_reproject` before adopt |
| P0-4 | Upsert keeps stale raw_record_id | Event/session always rebind `raw_record_id` to newest observation |
| P1-1 | force_rescan leaves redacted payload | Re-observed previously_seen rows restore payload/native_json/parse_state |
| P1-2/enc | Enc drill without blobs | Enc drill forces large line + requires blob files pre/post restore |
| P1-3 | Usage epoch labels only | Non-cumulative usage IDs include epoch key |

## Residual (still reject live sole archive / public)

These are **not** open code defects on tip; they are calendar/human gates:

- 500-step / 21-day live soak (JOE-1428) — launchd instrumented; run_count early
- Optional third-party firm review (first-party re-review done)
- Joseph publication approval (JOE-1449)

Product remains private alpha. Not sole archive.
