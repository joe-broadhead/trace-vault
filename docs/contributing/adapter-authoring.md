# Adapter authoring

How to add support for a new agent harness. Read the
[support matrix](../providers/SUPPORT_MATRIX.md) first: a new provider starts
as **Supported**, with the limits it really has.

## Steps

1. Implement `tv_adapters::sdk::Adapter` in `crates/tv-adapters/src/providers/<name>.rs`.
2. Declare the module in `crates/tv-adapters/src/providers/mod.rs` and register
   the adapter in `crates/tv-adapters/src/registry.rs`.
3. Add a synthetic fixture under `fixtures/providers/<name>/` (no real
   sessions, secrets or personal data).
4. Teach discovery where the store lives:
    - the store directory to `STORE_MARKERS` in `crates/tv-ingest/src/discover.rs`;
    - the provider's session directory (not its whole home) and its class to
      `CONVENTIONAL` in `crates/tv-ingest/src/config.rs`, so `enroll` and
      `context-pack --refresh` find it.
5. Add conformance coverage in `crates/tv-adapters/src/conformance.rs` (JSONL
   normalize and/or SQLite batch). A SQLite fixture is also listed in
   `SQLITE_FIXTURES`, which embeds it so an installed binary can run
   `trace-vault conformance`.
6. Document it: a row in [`docs/providers/SUPPORT_MATRIX.md`](../providers/SUPPORT_MATRIX.md),
   a page `docs/providers/<name>.md` (copy an existing one), and its entry in
   `mkdocs.yml`.
7. Run `cargo test -p tv-adapters -p tv-ingest --locked` and
   `cargo run -p tv-cli -- conformance`.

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

## SQLite cursor contract

A SQLite adapter with a composite JSON cursor (`{"session":N,"part":M}`) must:

- read each key's table with `rowid > N ORDER BY rowid LIMIT …`, and emit one raw record per row read, at coordinate `<key>:rowid:<rowid>:g<generation>`;
- write every key back in the cursor it returns, including tables the file lacks;
- map each key to its table in `hwm_key_to_table` (`crates/tv-ingest/src/sqlite_snap.rs`). An unmapped key fails the source loudly, because its in-place updates could not be detected.

Ingest relies on this to re-read rows that changed in place. It versions every row (by `time_updated` or `updated_at` plus column lengths when the table has that clock, by content otherwise), then asks the adapter for exactly the changed rows by placing every other key past its end. The vault records each re-read row as a new observation of the same coordinate.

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
