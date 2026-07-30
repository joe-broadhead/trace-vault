# Canonical data model (v0.1 RC)

## Core tables (schema user_version 3)
- installations, source_objects, source_cursors
- ingest_runs, ingest_batches, snapshots, schema_observations
- blobs, raw_records, quarantine
- sessions, events, edges, tool_executions, occurrences
- branches, correlations, turns
- usage_records, pricing_snapshots
- repositories, repository_locations, file_effects
- search_docs, search_fts
- tombstones, audit_log, encryption_meta, vault_config, derivation_runs, meta

## Migrations
Ordered SQL in `crates/tv-store/src/schema.rs` (`MIGRATION_V1`…`V3`). Opening a newer user_version fails closed.
