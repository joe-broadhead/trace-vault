# Live soak progress (JOE-1428) — 2026-08-02

**Privacy:** counts and exit codes only — no raw/session text.

## Goals vs actual

| Metric | Target | Actual (this machine) |
|--------|--------|------------------------|
| Ingestion steps with `ingest_rc=0` | ≥ 500 | **run_count=9** early; runs 7–9 green ingest; calendar incomplete |
| Active calendar days | ≥ 21 | **2** (`2026-08-01`…`2026-08-02`) |
| launchd agent | loaded hourly | **loaded** `com.trace-vault.dogfood` |
| Free disk | ≥ 5–20 GiB headroom | ~**9–11 GiB** free after cache reclaim (vault ~29 GiB) |

## Evidence locations

| Artifact | Path |
|----------|------|
| Step metrics (redacted NDJSON) | `~/.trace-vault-dogfood/soak-state/metrics.ndjson` (local, not committed) |
| run counter | `~/.trace-vault-dogfood/soak-state/run_count` |
| launchd log | `~/.trace-vault-dogfood/soak-state/launchd.log` |
| Fixture accelerated soak | `dist/soak-report.json` (`passed: true`, 50 cycles) |
| Backup/restore/reingest drills | `dist/rc-drills-report.json` (`passed: true`) |
| Upgrade-open drill | `dist/upgrade-open-drill-report.json` (`passed: true`) |
| Private dogfood snapshot | `docs/release/DOGFOOD_PRIVATE.md` |
| Soak automation | `scripts/live-dogfood-step.sh`, `docs/release/SOAK.md` |

## Stabilization (2026-08-01 → 02)

Root causes of flaky hourly steps (grounded in ops + script):

1. **Disk full** — SQLite `database or disk is full` on ~21 GiB dogfood vault.
2. **vault.lock EAGAIN** — exclusive `fs2` lock; concurrent status/ingest.
3. **Slow `status`** — `COUNT(*)` over multi‑GB tables holds lock past next hourly tick.
4. **run_count burn** on lock failures.

Fixes on `main` (see git log for `fix(soak):*` / status-cache):

- Lock retries + soft-skip without burning `run_count`
- Status wall-time cap (`TV_STATUS_TIMEOUT_SEC`)
- **Meta-cached status counts** (refreshed on `finish_run` / rebuild) so multi‑GB vaults are O(1)
- Min free-disk gate (`TV_MIN_FREE_KB`, default 5 GiB)
- Nested ingest JSON metrics parsing
- macOS mkdir lock (no `flock(1)`)

## Manual green step (proof)

| Field | Value |
|-------|--------|
| run | 7 / 500 |
| at | 2026-08-01T21:26:27Z |
| duration_sec | ~3832 |
| ingest_rc | **0** |
| sources_processed | 1025 |
| stats.inserted | 945 |
| errors | 0 |
| vault size | ~21 GiB |
| binary | `trace-vault 0.1.0-alpha.4` @ `c9f62eb` |

## Upgrade / restore qualification (fixture)

Not a full copy of the 21 GiB dogfood vault (insufficient free disk for a second copy). Fixture-backed evidence on current binary:

- `scripts/rc-drills.sh` → backup → restore → verify → rebuild → re-ingest (**passed**)
- `dist/upgrade-open-drill-report.json` → init/ingest/verify/doctor on schema v4 (**passed**)

Live dogfood full-file backup requires external storage with ≥ vault size + headroom.

## Remaining to close JOE-1428

1. ≥500 successful hourly (or scheduled) steps with healthy metrics.
2. ≥21 distinct calendar days of activity.
3. Optional: external-disk backup of live dogfood + restore drill log.
4. Keep free space ≥10–20 GiB (or move vault volume).

## Ops note 2026-08-02

- Disk reclaimed when free space fell near the min-free soak gate (Google/Homebrew caches + debug targets).
- launchd multi-hour ingest observed running; `run_count` still early vs 500/21d.
- Re-audit **code** items + branch protection + structured re-review closed; residual gates are soak calendar + Joseph publish (optional third-party).

## Remaining for public / live-history RC (JOE-1449)

Code remediations + protected `main` + re-review of tip: done. Still **HOLD** until soak (JOE-1428) and Joseph explicit approval.
