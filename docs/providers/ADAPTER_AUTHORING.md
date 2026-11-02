# Adapter authoring guide

## Steps

1. Implement `tv_adapters::sdk::Adapter` in `crates/tv-adapters/src/providers/<name>.rs`.
2. Register in `registry.rs` and list in `SUPPORT_MATRIX.md` + `docs/providers/<name>.md`.
3. Add sanitized fixtures under `fixtures/providers/<name>/` (no real secrets/PII).
4. Add the store directory to `STORE_MARKERS` in `tv-ingest::discover`, and the
   provider's session directory (not its whole home) to `CONVENTIONAL` in
   `tv-ingest::config`.
5. Add conformance coverage (JSONL normalize and/or SQLite batch). A SQLite
   fixture is also listed in `SQLITE_FIXTURES` in `conformance.rs`, which embeds
   it so an installed binary can run `trace-vault conformance`.
6. Run: `cargo test -p tv-adapters --locked` and `trace-vault conformance`.

## SDK contract

- `capabilities()` — honest flags (do not claim branches if only derived later)
- `schema_fingerprint` — stable string for drift detection
- `normalize_jsonl` / `read_sqlite_batch` — emit `RawRecordEnvelope` + `CanonicalEmission`
- Never open native SQLite for write; use ingest snapshot helpers
- Never write vault tables directly
- Handoff markers: a JSONL adapter passes `jsonl_base` a `user_text` function
  that returns the text a user-authored message line starts with, and `None`
  for every other line (tool results, injected context, subagent prompts). A
  SQLite adapter calls `apply_handoff_if_first` with that text and a check that
  the row is its session's first user-authored row in the snapshot.
- A line longer than `max_record_bytes` never reaches the adapter; the pipeline
  quarantines a hash stub for it.

## Anti-patterns

- Flattening branches into a linear transcript
- Deduping by text and dropping provenance
- Reading live SQLite unsafely without backup snapshot
- Indexing raw payloads into FTS
- Ingesting FTS shadow tables (Hermes)
- Silent drop of unknown event types

## Privacy for fixtures

Synthetic only. Secret scan before commit.

## Reference adapter

The generic adapters in `crates/tv-adapters/src/reference.rs` serve the
conformance suite (`crates/tv-adapters/src/conformance.rs`) and tests. Ingest
uses them only for files no provider claims, and only with
`--include-unrecognized`.
