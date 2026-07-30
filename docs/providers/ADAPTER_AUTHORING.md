# Adapter authoring guide (M2)

1. Implement `tv_adapters::sdk::Adapter` in `crates/tv-adapters/src/providers/`.
2. Register in `registry.rs`.
3. Add sanitized fixtures under `fixtures/providers/<name>/`.
4. Extend discovery heuristics in `tv-ingest::discover` if paths are conventional.
5. Add conformance cases; run `trace-vault conformance`.
6. Document fingerprints and tested versions here and in SUPPORT_MATRIX.md.

Adapters **must not**:
- Open native stores for write
- Write directly to vault tables (emit envelopes only)
- Double-count FTS/index projections
- Drop unknown event types silently
