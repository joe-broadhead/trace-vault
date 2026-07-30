# Architecture layers (M1)

1. **Source** — installations, source objects, schema observations, snapshots, cursors, ingest runs/batches
2. **Raw** — immutable `raw_records` + content-addressed `blobs` with exact provenance coordinates
3. **Canonical** — sessions, events, edges, tool_executions, occurrences (always reference `raw_record_id`)
4. **Derived** — deferred to M3 (turns, FTS, aggregates)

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
Adapters cannot open stores outside shared snapshot/reader services or write arbitrary tables — they only emit envelopes + emissions consumed by `Vault::commit_batch`.
