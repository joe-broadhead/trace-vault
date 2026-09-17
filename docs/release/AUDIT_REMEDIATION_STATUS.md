# Audit remediation status

> Superseded 2026-08-02 by `V1_JOSEPH_GO.md`, `V1_SOLE_ARCHIVE_DECISION.md`, and `PUBLISH_1.0.0.md`.

**Last tip documented:** `b14b197` — required CI green (test/msrv/dual-build/macos)  
**Package:** `0.1.0-alpha.4` · private · not sole archive

## Closed in code (static re-audits of `cd7009ce` and `2efb87f`/`20e0dea`)

Independent inventory, provisional hard-fail, full row content hashes, provenance rebind,
force_rescan payload restore, GC outbox, JSONL v3 prefix, StarTrace meta, Codex session,
restore full integrity + rebuild + **adapter reproject compare** (JSONL + SQLite live re-read /
sealed native hash gate), backup blob inventory + key fingerprint, enc-backup drill with
AES-GCM blob, usage epochs in IDs, dual-build hard identity gate (default), fixture table
inventories, MSRV CI, protected main, multi‑GB `status` meta cache (invalidate on batch/delete;
refresh on finish_run/rebuild), FULL_INTEGRITY full search_payload + event_payload scans,
clippy items-after-test fix, Windows snapshot cleanup (drop handles + retry).

## Still open (cannot be closed by engineering alone)

| Item | Status |
|------|--------|
| 500-step / 21-day live soak | **In progress** (launchd); calendar |
| Third-party firm independent review | Not engaged (first-party re-review done) |
| Joseph explicit publication approval | Human only |
| Upstream-pinned StarTrace binary capture | PROVENANCE slots empty until real pin |
| Invoice-grade usage / confirmed Grok tick unit | Explicitly non-authoritative |

## Use matrix

| Use | Allowed? |
|-----|----------|
| Private engineering | Yes |
| Synthetic fixtures | Yes |
| Disposable provider copies | With caution |
| Live irreplaceable sole archive | **No** until soak + human gates |
| Public release | **No** |
