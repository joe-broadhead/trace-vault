# Testing

```sh
cargo test --workspace --locked
cargo test -p tv-store --test fault_injection
cargo test -p tv-store --test scale_budgets
cargo run -p tv-cli -- conformance
```

Release dry-run: `./scripts/release-candidate.sh`.
