# How trace-vault works

trace-vault reads the session histories coding agents keep on your machine,
keeps an exact copy of every record it reads, and builds a searchable,
cross-agent view of them in one local SQLite database. It never writes to an
agent's files, and it never needs the network.

## Collection

1. **Discover.** Walk the roots you name (or that `enroll` finds), and
   classify each `.jsonl`, `.db`, `.sqlite` or `.sqlite3` file by the
   provider store it sits in. Files no provider claims are skipped and counted.
2. **Read.** JSONL files are read from a byte cursor, so a pass reads only
   what was appended. SQLite stores are copied with SQLite's online backup
   API, and the copy is read from per-table row cursors plus a change version
   per row, so rows updated in place are noticed.
3. **Commit.** Each batch of records commits atomically with its cursor. A
   crash leaves the cursor at the last committed batch, and re-reading a batch
   stores nothing twice.
4. **Derive.** Turns, branches, correlations, usage, file effects,
   repositories and the search index are rebuilt from what was stored.

## Layers

| Layer | Tables | Rule |
|---|---|---|
| **Source** | installations, source objects, cursors, ingest runs and batches | Where data was found and how far it has been read. |
| **Raw** | `raw_records`, `blobs`, `quarantine` | The exact bytes observed, with a SHA-256 content hash and the coordinate they came from (a byte range, or a table row). Append-only, except for operator-initiated `delete`, `retention`, `ingest --force-rescan` and `encrypt-key --reencrypt`, which are audited. |
| **Canonical** | sessions, events, edges, tool executions, occurrences | One normalised model across providers. Every row points at the raw record it came from. |
| **Derived** | turns, branches, correlations, usage, file effects, repositories, search | Disposable. `rebuild` wipes and recreates them, byte for byte, from the layers above. |

Table details: [Data model](../reference/data-model.md).

## Accounting

- Every record read ends in an explicit state: stored, quarantined (kept but
  not trusted for the canonical layer), excluded, or failed with a reason.
  `verify` and `status` count them.
- Re-ingesting an unchanged source stores nothing new. A SQLite row the agent
  updated in place is stored as one new observation of the same coordinate.
- The same content seen in several sessions (a fork, a copy, a handoff seed)
  is recorded as several **occurrences** and may be correlated, but is never
  merged into one execution or counted twice as unique work.
- Similarity never deletes or hides evidence.

## Context Packs and lineage

A [Context Pack](../guides/context-packs.md) is a bounded, deterministic
projection of one or more sessions, for continuing the work in another agent
harness. When the new session is ingested, a marker on its first line links it
back to the origin as a `handoff` edge, so lineage across harnesses is
evidence the vault observed, not a claim.

## Privacy

Search indexes only redacted text. Encryption of oversized records is
optional, with the key in a file outside the vault, the macOS keychain, or
inside the vault. Deletion is by provenance and survives a rebuild. Details:
[Privacy](../security/privacy.md) and the [threat model](../security/THREAT_MODEL.md).

## Code layout

```text
tv-domain      pure contracts: ids, hashing, canonical and raw types, the Context Pack
   ↑
tv-store       SQLite schema and migrations, the commit engine, verify, export, security
tv-adapters    one adapter per provider, the registry, conformance suites
   ↑
tv-ingest      discovery, JSONL cursors, SQLite snapshots, the ingest pipeline
   ↑
tv-cli         the trace-vault binary: argument parsing and output only
```

`tv-store` and `tv-adapters` depend only on `tv-domain`; `scripts/check_deps.sh`
enforces the direction. Adapters never open the vault: they emit records and
canonical rows, and only the store's commit writes tables
([ADR 0004](../adr/0004-adapter-isolation.md)).
