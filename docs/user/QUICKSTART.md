# Quickstart (Blood `0.0.25` edition)

Prerequisites: Blood `0.0.25`, `clang`, `libsqlite3` (+ FTS5), OpenSSL `libcrypto`, and `libzstd`.

```sh
make build                     # builds ./tv/trace-vault (--release --opt z --lto full --strip-blame)
./tv/trace-vault banner        # optional startup banner
./tv/trace-vault init
./tv/trace-vault encrypt-key   # optional: enable TV02 full encryption (or --migrate on existing vault)
./tv/trace-vault ingest --root "$HOME/.claude" --root "$HOME/.pi"
./tv/trace-vault search "error"
./tv/trace-vault verify
./tv/trace-vault backup --out ~/Backups/trace-vault
```

Run `make ci` for the full local verification gate (C shim LOC `< 1,000`, strict `-Werror`, `blood check --all-errors`, native + `ASan + UBSan` tests, zero-network `make seal`, conformance, and smoke test).

Default vault: `~/.trace-vault` (override with `--vault` / `TRACE_VAULT_DIR`).

**Not a sole archive.** Keep native provider stores. See [`docs/release/V1_SOLE_ARCHIVE_DECISION.md`](../release/V1_SOLE_ARCHIVE_DECISION.md).

Provider classes (GA vs Supported): [`docs/providers/SUPPORT_MATRIX.md`](../providers/SUPPORT_MATRIX.md).

Historical Rust `1.0.0` quickstart and source: branch `rust-archive` (tag `rust-archive-9431342`).

Troubleshooting: `./tv/trace-vault doctor` and `./tv/trace-vault support-bundle --out /tmp/tv-support`.
