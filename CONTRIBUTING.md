# Contributing to trace-vault

## Principles
- Keep all application logic in pure Blood `0.0.25` under `tv/`; keep `tv/c/` strictly under **1,000 total lines** (`.c` + `.h`, CI-gated).
- Never hand-roll cryptography or parse untrusted input in C.
- Never mutate native provider stores.
- Never silently drop records or swallow SQLite/I/O errors.
- Do not put real user traces or secrets into the repository.

## Workflow
1. Branch from `master`.
2. `make check` (C LOC `< 1,000` gate, strict `clang -Werror`, `blood check --all-errors`).
3. `make test` (`TRACE_VAULT_FIXTURES_DIR=$PWD/fixtures/providers blood test --timeout 180 --all-errors`).
4. `make sanitize` (`blood test --dev --asan` and `blood test --dev --ubsan`).
5. `make seal && make conformance && make smoke`.
6. Update docs and fixtures when contracts change.

## CI Gates
- `.github/workflows/ci.yml` runs on `ubuntu-latest` and `macos-latest` with pinned Blood `0.0.25` installer SHA-256 verification, strict C `-Werror`, `< 1,000` C LOC gate, native tests, ASan/UBSan tests, release build (`--release --opt z --lto full --strip-blame`), network symbol seal check, conformance, smoke test, action pin / pipe-to-shell check, version check, and `mkdocs build --strict`.

## License
Contributions are dual-licensed Apache-2.0 OR MIT.

Historical Rust `1.0.0` source is preserved on branch `rust-archive` (tag `rust-archive-9431342`).
