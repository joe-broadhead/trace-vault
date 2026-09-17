# Adapter authoring guide

## Steps

1. Implement `tv_adapters::sdk::Adapter` in `crates/tv-adapters/src/providers/<name>.rs`.
2. Register in `registry.rs` and list in `SUPPORT_MATRIX.md` + `docs/providers/<name>.md`.
3. Add sanitized fixtures under `fixtures/providers/<name>/` (no real secrets/PII).
4. Extend discovery heuristics in `tv-ingest::discover` for conventional paths.
5. Add conformance coverage (JSONL normalize and/or SQLite batch).
6. Run: `cargo test -p tv-adapters --locked` and `trace-vault conformance`.

## SDK contract

- `capabilities()` — honest flags (do not claim branches if only derived later)
- `schema_fingerprint` — stable string for drift detection
- `normalize_jsonl` / `read_sqlite_batch` — emit `RawRecordEnvelope` + `CanonicalEmission`
- Never open native SQLite for write; use ingest snapshot helpers
- Never write vault tables directly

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

The conformance self-test adapters in `crates/tv-adapters/src/reference.rs` are
exercised by `crates/tv-adapters/src/conformance.rs`; see `run_reference_suite`
for a template.
