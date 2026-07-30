# Canonical data model (v0.1 RC)

## Core tables (schema user_version 3)
- installations, source_objects, source_cursors
- ingest_runs, ingest_batches, snapshots, schema_observations
- blobs, raw_records, quarantine
- sessions, events, edges, tool_executions, occurrences
- branches, correlations, turns
- usage_records, pricing_snapshots
  - Derived by `rebuild` / `ingest --rebuild` from event payloads (Claude `message.usage`, Grok `params.update.usage` + `costUsdTicks`, OpenCode `tokens`/`cost`/`modelID`, Pi `message.usage.cost`).
  - Fields: input/output/cache_read/cache_write/reasoning tokens, `native_cost` (provider-reported when present), `estimated_cost` (from `pricing_snapshots` rates — approximate).
  - Grok turn usage is **cumulative** — vault keeps max running total per **native session**+model (does not sum turns). Grok session ids resolve from payload paths or the session directory name — never a global `"default"`.
  - Grok `costUsdTicks → USD` assumes `/ 1e9`; treat as provisional until confirmed against upstream billing docs.
  - CLI: `trace-vault usage` → totals + per-session rollup.

### Verify vs incompleteness
- **Hard fail (`ok=false`):** FK/integrity, raw/blob hash issues (inline payload is serde `inline` snake_case), dangling tool **references** (`tool_ref_orphans`), edge orphans, tombstone search leaks.
- **Incompleteness (note + CLI exit 2 only):** open tool call without result when session/event refs are valid (`tool_half_orphans`).
- repositories, repository_locations, file_effects
- search_docs, search_fts
- tombstones, audit_log, encryption_meta, vault_config, derivation_runs, meta

## Migrations
Ordered SQL in `crates/tv-store/src/schema.rs` (`MIGRATION_V1`…`V3`). Opening a newer user_version fails closed.
