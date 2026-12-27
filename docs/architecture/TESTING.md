# Testing

The test suite lives in `tv/tests.blood` (`TV-01`..`TV-25` adversarial invariants) and runs against the Blood `0.0.25` runtime and thin `< 1,000`-line C shim (`tv/c/`).

```sh
make check         # C shim LOC < 1,000 gate + strict clang -Werror + blood check --all-errors
make test          # TRACE_VAULT_FIXTURES_DIR=$PWD/fixtures/providers blood test --timeout 180 --all-errors
make sanitize      # blood test --dev --asan and blood test --dev --ubsan
make seal          # Release build (--opt z --lto full --strip-blame) + zero-network symbol check
make conformance   # ./tv/trace-vault --json conformance fixtures/providers
make smoke         # init -> ingest -> verify -> doctor -> search -> context-pack against fixtures
make ci            # Runs all of the above in sequence
```

## Additional scripts

```sh
TRACE_VAULT_BIN=./tv/trace-vault SOAK_CYCLES=20 ./scripts/soak.sh
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/encrypted-backup-drill.sh
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/fault-kill-harness.sh
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/fixture-accounting.sh
python3 bench/compare.py --blood-only
```

Never run automated soak or fault-kill scripts against `~/.trace-vault` or live private agent stores. Historical Rust `1.0.0` tests are preserved on branch `rust-archive` (tag `rust-archive-9431342`).
