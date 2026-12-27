# Adapter authoring guide

All provider adapters live in pure Blood `0.0.25` under `tv/adapters.blood` and discovery lives under `tv/ingest.blood` (historical Rust adapters are preserved on branch `rust-archive`, tag `rust-archive-9431342`).

## Steps

1. Implement normalization / SQLite batch reading in `tv/adapters.blood` and add the provider id to `all_providers()` (and `canonical_provider()` if it has an alias).
2. Update `SUPPORT_MATRIX.md` and `docs/providers/<name>.md`.
3. Add sanitized synthetic fixtures under `fixtures/providers/<name>/` (no real secrets/PII).
4. Extend confined discovery heuristics in `tv/ingest.blood` for conventional paths.
5. Add conformance coverage in `cmd_conformance` (`tv/adapters.blood`) and adversarial tests in `tv/tests.blood`.
6. Run `make test` and `./tv/trace-vault --json conformance fixtures/providers` (or `make ci`).

## Adapter contract

- Honest capability reporting and `api_version` / `enrollable` metadata in `cmd_adapters`
- Stable schema fingerprints for drift detection
- Emit raw record envelopes and canonical emissions only; never write vault tables directly
- Never open native SQLite for write; use the read-only snapshot helpers (`file:...?mode=ro`, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`) backed by `tv/c/tv_sqlite.c`

## Anti-patterns

- Flattening branches into a linear transcript
- Deduping by text and dropping provenance
- Reading live SQLite unsafely without a read-only backup snapshot
- Indexing raw payloads into FTS
- Ingesting FTS shadow tables (Hermes)
- Silent drop of unknown event types
- Parsing untrusted input in the thin C shim (`tv/c/`)

## Privacy for fixtures

Synthetic only. Secret scan before commit.

## Reference adapters

The conformance self-test adapters (`reference` and `reference-sqlite`) are registered in `tv/adapters.blood` and exercised by `cmd_conformance` (`./tv/trace-vault --json conformance fixtures/providers`).
