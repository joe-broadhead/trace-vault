# Quickstart

```sh
cargo build --locked --release
./target/release/trace-vault init
./target/release/trace-vault discover --root "$HOME/.claude"
./target/release/trace-vault ingest --root "$HOME/.claude"
./target/release/trace-vault search "error"
./target/release/trace-vault verify
```

Troubleshooting: `trace-vault doctor` and `trace-vault support-bundle --out /tmp/tv-support`.
