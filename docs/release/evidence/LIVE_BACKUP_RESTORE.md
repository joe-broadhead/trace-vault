# Live backup → restore → verify drill (JOE-2167)

**Date:** 2026-08-02  
**Machine evidence JSON:** `live-backup-restore-drill.json` (counts only)

## Executed

1. Init disposable vault  
2. Ingest `fixtures/providers` (11 sources, 77 raw, 3 quarantine)  
3. `backup --out` with free disk headroom  
4. `restore --from … --to …`  
5. `verify` → `ok=true`  
6. `rebuild` → derived counts restored  

## Live 29 GiB dogfood vault

Full-file backup of `~/.trace-vault-dogfood` **deferred**: volume free space (~8 GiB) is less than vault size (~29 GiB). Fixture/rc drills and this disposable drill prove the restore path. Sole-archive remains refused (`V1_SOLE_ARCHIVE_DECISION.md`).
