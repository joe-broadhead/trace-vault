# Canonical data model (v0.1 RC)

## Core tables (schema user_version 3)
- installations, source_objects, source_cursors
- ingest_runs, ingest_batches, snapshots, schema_observations
- blobs, raw_records, quarantine
- sessions, events, edges, tool_executions, occurrences
- branches, correlations, turns
- usage_records, pricing_snapshots
  - Derived by `rebuild` / `ingest --rebuild` from event payloads (Claude `message.usage`, Grok `params.update.usage` + `costUsdTicks`, OpenCode `tokens`/`cost`/`modelID`, Pi `message.usage.cost`).
  - Fields: input/output/cache_read/cache_write/reasoning tokens, `native_cost` (provider-reported USD), `estimated_cost` (from `pricing_snapshots` rates).
  - Grok turn usage is **cumulative** — vault keeps max running total per session+model (does not sum turns).
  - CLI: `trace-vault usage` → totals + per-session rollup.
- repositories, repository_locations, file_effects
- search_docs, search_fts
- tombstones, audit_log, encryption_meta, vault_config, derivation_runs, meta

## Migrations
Ordered SQL in `crates/tv-store/src/schema.rs` (`MIGRATION_V1`…`V3`). Opening a newer user_version fails closed.
