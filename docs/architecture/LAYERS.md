# Architecture layers

1. **Source** — installations, source objects, schema observations, snapshots, cursors, ingest runs/batches
2. **Raw** — immutable `raw_records` + content-addressed `blobs` with exact provenance coordinates
3. **Canonical** — sessions, events, edges, tool_executions, occurrences (always reference `raw_record_id`)
4. **Derived** — turns, branches, correlations, usage, aggregates and FTS5 (all rebuildable via `rebuild` / `ingest --rebuild`)

## Dependency direction

```
tv.native (extern service TvSys -> tv/c/ thin C shim < 1,000 LOC)
   ↑
tv.domain / tv.redact
   ↑
tv.store     tv.adapters     tv.ops
   ↑              ↑             ↑
   └──────── tv.ingest ─────────┘
                  ↑
               tv.cli (tv.main)
```

CLI must not contain business logic beyond argument parsing and presentation.
Adapters cannot open stores outside shared read-only snapshot/reader services or write arbitrary tables — they only emit envelopes + emissions committed atomically by `tv.store`.
