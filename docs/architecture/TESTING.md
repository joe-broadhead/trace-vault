# Testing

```sh
cargo test --workspace --locked
cargo test -p tv-store --test fault_injection
cargo run -p tv-cli -- conformance
```

The scale budgets assert wall-clock time, so the default suite skips them.
Run them on purpose, ideally in release mode:

```sh
cargo test --release -p tv-store --test scale_budgets -- --ignored
```

tv-store's own tests turn on its `fault-inject` feature, which compiles the
`TRACE_VAULT_INJECT_COMMIT_FAIL[_AFTER]` hooks. Release builds leave it off.

Release dry-run: `./scripts/release-candidate.sh`.
