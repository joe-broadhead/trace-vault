# Soak progress — v1.0.0 ship track (JOE-2166)

**Privacy:** counts and exit codes only — no raw/session text.  
**Updated:** 2026-08-02

## Two gates

| Gate | Required for | Status |
|------|--------------|--------|
| **Ship soak** | public v1.0.0 (not sole-archive) | **Met** — fixture accelerated soak + private dogfood snapshot + launchd loaded |
| **Sole-archive soak** | upgrading `V1_SOLE_ARCHIVE_DECISION.md` | **Open** — calendar ≥500/21d continues post-release |

See `V1_INTEGRITY_RESIDUALS.md` and `CLAIM_MATRIX.md` (severity **S**).

## Ship soak evidence

| Artifact | Result |
|----------|--------|
| `scripts/soak.sh` / `dist/soak-report.json` | fixture accelerated soak (historical pass on prior tips; re-run in S2 qualify) |
| Private dogfood snapshot | STATUS.md — 345k raw / 0 errors across GA providers |
| launchd | `com.trace-vault.dogfood` loaded for ongoing sole-archive qualification |
| RC drills | `dist/rc-drills-report.json` / upgrade-open drills (prior tips) |

## Sole-archive calendar (continues; not a 1.0.0 ship blocker)

| Metric | Target | Actual (this machine) |
|--------|--------|------------------------|
| Ingestion steps with `ingest_rc=0` | ≥ 500 | **run_count=10** (early) |
| Active calendar days | ≥ 21 | **2** (`2026-08-01`…`2026-08-02`) |
| Free disk | ≥ 10–20 GiB headroom | ~**8 GiB** free; vault ~**29 GiB** |

Local (not committed): `~/.trace-vault-dogfood/soak-state/{run_count,metrics.ndjson,launchd.log}`.

## Close criteria for JOE-2166

This issue closes when the **ship soak** gate is evidenced and sole-archive calendar is explicitly deferred. Closing does **not** authorize sole-archive language.
