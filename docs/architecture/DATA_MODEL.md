# Canonical data model (contract 0.3.1)

## Core tables
- installations, source_objects, source_cursors
- ingest_runs, ingest_batches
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
- **Hard fail (`ok=false`):** FK/integrity, raw/blob hash issues (inline payload is serde `inline` snake_case), dangling tool **references** (`tool_ref_orphans`), edge orphans, tombstone search leaks, FTS/docs drift (a search index built by an older derivation version is reported as `search_index_stale=true`, not a failure; `rebuild` refreshes it), cursor≠last batch, **JSONL byte-range gaps/overlaps/cursor mismatch**, **SQLite HWM max vs cursor** (past/missing evidence, missing HWM key, missing **prefix** rowids).
- **Not a conflict:** several content hashes at one SQLite rowid coordinate. A row the provider updated in place is a new raw observation of the same coordinate, and every observation is kept. Several hashes at one JSONL byte range are a mid-file rewrite and a hard fail (`coord_hash_conflicts`).
- **Incompleteness (exit 2, `ok` may still be true):** open tool half-pairs; **sparse SQLite middle rowids** under HWM (provider deleted/skipped ids while autoincrement advanced — common on OpenCode).
- **Incompleteness (note + CLI exit 2 only):** open tool call without result when session/event refs are valid (`tool_half_orphans`); a **handoff edge whose origin session is not ingested** (`handoff_origin_orphans`) — the seed and its target session are still valid evidence.
- **Hard fail (`ok=false`), handoff:** a **handoff cycle** (A seeded B and B seeded A) — invalid lineage.
- **Hard fail (`ok=false`), encryption:** a sealed row (`events.payload_sealed` / `tool_executions.metadata_sealed`) that does not open with the vault key or disagrees with its raw record (`sealed_payload_issues`), and any encrypted blob when the key is missing or mismatched. Plaintext blobs left from before encryption are a warning (`plaintext_blobs`). See ADR 0012.

### Cross-harness handoff lineage
- A seeded session's first user message begins with an in-band marker
  `[trace-vault:handoff v1 pack=… origin=… logical=…]` (rendered by harness-relay
  from a Context Pack). Adapters honour it only as the whole first line (after
  optional whitespace) of the session's first user-authored message; tool
  output, file contents, injected context, and later messages never count.
- On ingest it becomes `edges(edge_type='handoff')` from the origin **vault
  session id** to the seeded session, with `evidence_json` citing the pack id.
  The session's `metadata_json.logical_session_id` is set and preserved across
  later observations.
- The deterministic edge id makes re-ingest idempotent.
- Deleting origin evidence cascades: the descendant seed raw record(s) are
  tombstoned and redacted in the same transaction, so `rebuild` can never
  resurrect origin content embedded in a handoff segment. Native stores are
  never modified.

### Source coordinate conventions (for reconciliation)
- JSONL: `byte:{start}-{end}:g{generation}` — ranges must be non-overlapping and contiguous per generation; cursor byte position must equal max end for that generation.
- SQLite table HWM: `session|message|part|event|sessions|messages|acp_replay|subagent|session_v2|session_message|conversations|entries:rowid:{n}:g{generation}` — cursor JSON high-water marks must equal max observed rowid per table. A row updated in place keeps its coordinate and adds an observation. The generation moves only when the file is replaced or shrinks, or a cursor table is emptied. OpenCode's `opencode` adapter reads the v1 tables and the v2 `session_v2`/`session_message` tables from the same file. A harness-relay bot database may contain only the v2 tables. Extra columns are ignored.
- repositories, repository_locations, file_effects
- source_observation_manifests, blob_delete_outbox
- source_row_versions — one change version per native SQLite row ingest has observed, so a pass re-reads only rows updated in place
- search_docs, search_fts
- tombstones, audit_log, encryption_meta, vault_config, derivation_runs, meta

## Derived projections

Counting rules:
- Copied/same content across sessions may emit `same_content` correlations (confidence 0.6) without merging.
- Tool call/result pairs emit `tool_call_result` correlations.
- Unique execution metrics should use non-inherited events only (operators: inspect lineage).

## Migrations
Ordered SQL in `crates/tv-store/src/schema.rs` (`MIGRATION_V1`…`V8`). Opening a newer user_version fails closed.
