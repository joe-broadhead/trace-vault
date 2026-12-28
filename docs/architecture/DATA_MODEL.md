# Canonical data model (contract 0.3.1)

## Core tables (schema user_version 5)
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
- **Hard fail (`ok=false`):** FK/integrity, raw/blob hash issues (inline payload is `inline` snake_case), encryption-boundary leaks (plaintext `native_json`, non-`aes-256-gcm-v2` event pointers, or unexpected plaintext FTS when encrypted without `--allow-plaintext-fts`), dangling tool **references** (`tool_ref_orphans`), edge orphans, tombstone search leaks, FTS/docs drift, cursor≠last batch, and **JSONL/`zstd_jsonl` per-generation byte-range continuity (`batch_range_gaps`)** (not SQLite HWM prefix rowids).
- **Incompleteness (exit 2, `ok` may still be true):** open tool half-pairs, quarantined/unknown records, outbox failures, orphan blobs, and handoff origin orphans.
- **Incompleteness (note + CLI exit 2 only):** open tool call without result when session/event refs are valid (`tool_half_orphans`); a **handoff edge whose origin session is not ingested** (`handoff_origin_orphans`) — the seed and its target session are still valid evidence.
- **Hard fail (`ok=false`), handoff:** a **handoff cycle** (A seeded B and B seeded A) — invalid lineage.

### Cross-harness handoff lineage
- A seeded session's first prompt begins with an in-band marker
  `[trace-vault:handoff v1 pack=… origin=… logical=…]` (rendered by harness-relay
  from a Context Pack). Adapters recognize it in any provider payload shape.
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
- SQLite table HWM: `session|message|part|event|sessions|messages|acp_replay|subagent|session_v2|session_message:rowid:{n}` — cursor JSON high-water marks must equal max observed rowid per table. OpenCode's `opencode` adapter reads the v1 tables and the v2 `session_v2`/`session_message` tables from the same file. A harness-relay bot database may contain only the v2 tables. Extra columns are ignored.
- repositories, repository_locations, file_effects
- source_observation_manifests, blob_delete_outbox
- search_docs, search_fts
- tombstones, audit_log, encryption_meta, vault_config, derivation_runs, meta

## Derived projections

Counting rules:
- Copied/same content across sessions may emit `same_content` correlations (confidence 0.6) without merging.
- Tool call/result pairs emit `tool_call_result` correlations.
- Unique execution metrics should use non-inherited events only (operators: inspect lineage).

## Encryption at rest (`TV02` / `aes-256-gcm-v2`)
When enabled via `trace-vault encrypt-key` (or `encrypt-key --migrate` for existing vaults), `encryption_meta` sets `algorithm = "aes-256-gcm-v2"`, `encryption_scope = "full"`, and `allow_plaintext_fts = "0"`. Plaintext *payloads and FTS* are eliminated: raw payloads (`raw_records.native_json = NULL`) and event bodies (`events.payload_json` stores a `blob_ref` JSON pointer) are stored as `TV02` OpenSSL `EVP` HKDF-SHA256 + AES-256-GCM blobs under relative `blobs/<hh>/<sha256>`, and `search_docs`, `search_fts`, and `turns.summary` stay empty unless the operator explicitly runs `rebuild --allow-plaintext-fts`. Operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, and timestamps) remains plaintext in SQLite.

## Migrations
Ordered SQL in `tv/store.blood` (`MIGRATION_V1`…`MIGRATION_V5`). Opening a newer `user_version` fails closed.
