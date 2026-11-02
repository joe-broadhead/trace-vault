# Quickstart (v1.0.0)

```sh
cargo build --locked --release
./target/release/trace-vault init
./target/release/trace-vault ingest --root "$HOME/.claude/projects" --root "$HOME/.pi/agent/sessions"
./target/release/trace-vault search "error"
./target/release/trace-vault verify
./target/release/trace-vault backup --out ~/Backups/trace-vault
```

Default vault: `~/.trace-vault` (override with `--vault` / `TRACE_VAULT_DIR`).

**Not a sole archive.** Keep native provider stores. See `docs/release/V1_SOLE_ARCHIVE_DECISION.md`.

Point `--root` at a provider's session directory, not a whole home: discovery
refuses your home directory, a directory containing it, and mount points. Files
no provider claims are skipped and counted as `unrecognized`.

Provider classes (GA vs Supported) and how files are classified:
`docs/providers/SUPPORT_MATRIX.md`.

Troubleshooting: `trace-vault doctor` and `trace-vault support-bundle --out /tmp/tv-support`.
