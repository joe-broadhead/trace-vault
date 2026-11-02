# Architecture layers

1. **Source** — installations, source objects (with their schema fingerprint), SQLite snapshot files, cursors, ingest runs/batches
2. **Raw** — immutable `raw_records` + content-addressed `blobs` with exact provenance coordinates
3. **Canonical** — sessions, events, edges, tool_executions, occurrences (always reference `raw_record_id`)
4. **Derived** — turns, branches, correlations, usage, aggregates and FTS5 (all rebuildable via `rebuild` / `ingest --rebuild`)

## Dependency direction

```
tv-domain
   ↑
tv-store     tv-adapters
   ↑              ↑
   └──── tv-ingest ────┘
            ↑
         tv-cli
```

CLI must not contain business logic beyond argument parsing and presentation.
Adapters cannot open stores outside shared snapshot/reader services or write arbitrary tables — they only emit envelopes + emissions consumed by `Vault::commit_batch_with_opts`.
