# Data model

The vault is one SQLite database (`vault.sqlite3`) plus a directory of blob
files. Its tables fall into the four layers described in
[Overview](../concepts/overview.md#layers). The schema is in
`crates/tv-store/src/schema.rs`.

## Tables

| Layer | Tables |
|---|---|
| Source | `installations`, `source_objects`, `source_cursors`, `source_row_versions`, `source_observation_manifests`, `ingest_runs`, `ingest_batches` |
| Raw | `raw_records`, `blobs`, `quarantine` |
| Canonical | `sessions`, `events`, `edges`, `tool_executions`, `occurrences` |
| Derived (rebuildable) | `turns`, `branches`, `correlations`, `usage_records`, `repositories`, `repository_locations`, `file_effects`, `search_docs`, `search_fts`, `derivation_runs` |
| Privacy and operations | `tombstones`, `blob_delete_outbox`, `audit_log`, `encryption_meta`, `vault_config`, `pricing_snapshots`, `meta` |

- **`source_row_versions`** keeps one change version per native SQLite row
  ingest has read, so a pass re-reads only rows updated in place.
- **`usage_records`** are derived from event payloads: Claude
  `message.usage`, Grok `params.update.usage` and `costUsdTicks`, OpenCode
  `tokens`/`cost`/`modelID`, Pi `message.usage.cost`. They hold input, output,
  cache-read, cache-write and reasoning tokens, a `native_cost` when the
  provider reported one, and an `estimated_cost` from `pricing_snapshots`
  (approximate). Grok turn usage is cumulative, so the vault keeps the largest
  running total per native session and model rather than summing turns. The
  Grok `costUsdTicks` to USD scale (`/ 1e9`) is provisional.
- **`audit_log`** records deletions, tombstone lifts and purges, backups,
  encryption changes and support bundles.

## Identities

Ids are derived from canonical JSON of their identity parts, hashed with
SHA-256 ([ADR 0002](../adr/0002-deterministic-ids.md)). Re-ingesting the same
record produces the same ids, and a different batch size does not change them.
The installation id is a random UUID stored once per vault.

A raw record's `content_hash` is the SHA-256 of its plaintext payload. Blob
files are named by that hash ([ADR 0009](../adr/0009-raw-blob-policy.md)).

## Source coordinates

Every raw record carries the exact place it was read from.

- **JSONL:** `byte:{start}-{end}:g{generation}`. Ranges are contiguous and
  non-overlapping within a generation, and the cursor equals the largest end.
- **SQLite:** `{table}:rowid:{n}:g{generation}`, where the table key is one of
  `session`, `message`, `part`, `event`, `sessions`, `messages`,
  `acp_replay`, `subagent`, `session_v2`, `session_message`, `conversations`
  or `entries`. The cursor records a high-water mark per table.

A SQLite row the provider updates in place keeps its coordinate and adds one
new raw observation; unchanged rows are not read again. The generation moves
only when the file is replaced or shrinks, or a cursor table is emptied. A
JSONL file rewritten mid-file is a different case: two hashes for one byte
range is a hard `verify` failure (`coord_hash_conflicts`).

## Handoff lineage

A Context Pack seed starts a new native session with a marker line:

```text
[trace-vault:handoff v1 pack=… origin=… logical=…]
```

An adapter honours it only as the whole first line (after optional
whitespace) of the session's first user-authored message. Tool output, file
contents a tool read, harness-injected context, subagent prompts, assistant
text and later messages never count. A JSONL source keeps this decision on its
cursor, so a message appended after an earlier pass is never treated as the
first.

On ingest the marker becomes `edges(edge_type='handoff')` from the origin
session to the seeded session, with `evidence_json` naming the pack, and the
session's `metadata_json.logical_session_id` is set. The edge id is
deterministic, so re-ingest does not duplicate it. Deleting origin evidence
also tombstones and redacts the seed records that embed it, in the same
transaction.

## Verify

`trace-vault verify` reports `ok`, counts and notes. It never repairs
anything.

**Hard failures** (`ok=false`, exit 3):

- SQLite `integrity_check` (or `quick_check` on a large vault without
  `--full`) or foreign-key violations;
- a raw or blob hash mismatch, a missing blob, a blob path outside `blobs/`;
- a tool reference to a missing event or session (`tool_ref_orphans`), an
  edge to a missing session;
- tombstoned content still in the search index, or the index out of step with
  its documents;
- a cursor that disagrees with the last committed batch, a JSONL byte-range
  gap, overlap or rewrite, a SQLite high-water mark past the evidence, or an
  unexplained gap below it;
- a handoff cycle;
- a sealed row that does not open with the vault key or disagrees with its raw
  record (`sealed_payload_issues`), or any encrypted blob when the key is
  missing or does not match.

**Incompleteness** (`ok` stays true, exit 2):

- an open tool call or result whose session and event references are valid
  (`tool_half_orphans`), normal for interrupted or in-flight agent work;
- SQLite rows the provider deleted below a high-water mark, when the source's
  row manifest proves they are gone;
- a handoff whose origin session was never ingested
  (`handoff_origin_orphans`).

**Notes** that do not change the exit code: a search index built by an older
derivation version (`search_index_stale=true`, fixed by `rebuild`), and
plaintext blobs left from before encryption was enabled (`plaintext_blobs`).

## Versions and compatibility

| Version | Value | Changes when |
|---|---|---|
| `SCHEMA_USER_VERSION` (SQLite `PRAGMA user_version`) | 8 | A migration is added. Migrations are ordered (`MIGRATION_V1` to `MIGRATION_V8`) and transactional; a shipped migration is never edited. |
| `CONTRACT_VERSION` | `0.3.1` | The public domain types change. |
| Context Pack `pack_version` | `1` | A breaking change to the [Context Pack contract](../contracts/context-pack.md). |
| Adapter parser versions | per adapter | An adapter reads a source differently. Listed by `trace-vault adapters`. |

- A write command upgrades an older vault in place. A read command on an older
  vault upgrades it once through a writer open, then reads.
- A vault with a newer `user_version` than the binary supports fails closed
  and is not touched. Install a newer binary; never lower `user_version`.
- An adapter declares a `schema_fingerprint` for each source it reads. A tool's
  version number alone is not schema identity.
- `--json` output is meant for automation: fields may be added, and a removal
  or rename is a breaking change noted in the changelog.
