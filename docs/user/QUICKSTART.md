# Quickstart (v1.0.0)

```sh
cargo build --locked --release
./target/release/trace-vault init
./target/release/trace-vault discover --root "$HOME/.claude" --root "$HOME/.pi"
./target/release/trace-vault ingest --root "$HOME/.claude" --root "$HOME/.pi"
./target/release/trace-vault search "error"
./target/release/trace-vault verify
./target/release/trace-vault backup --out ~/Backups/trace-vault
```

Default vault: `~/.trace-vault` (override with `--vault` / `TRACE_VAULT_DIR`).

**Not a sole archive.** Keep native provider stores. See `docs/release/V1_SOLE_ARCHIVE_DECISION.md`.

Provider classes (GA vs experimental): `docs/providers/SUPPORT_MATRIX.md`.

Troubleshooting: `trace-vault doctor` and `trace-vault support-bundle --out /tmp/tv-support`.
