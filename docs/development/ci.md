# CI

CI is defined in [`.github/workflows/ci.yml`](https://github.com/joe-broadhead/trace-vault/blob/main/.github/workflows/ci.yml).
It runs on every push to `main` and every pull request. All third-party
actions are pinned to a full commit SHA (`scripts/check_action_pins.sh` enforces
this), and the workflow requests only `contents: read`.

## Jobs

| Job | Runner | What it proves |
|-----|--------|----------------|
| `test` | ubuntu | fmt, clippy (`-D warnings`), version sync, action-pin policy, unit/integration tests, CLI smoke, SBOM generation, `cargo deny` (licenses/bans/sources/advisories), accelerated soak, dogfood qualify, fixture accounting, process-kill harness, RC drills, encrypted-backup drill, dual-build identity |
| `docs` | ubuntu | `mkdocs build --strict` (the site correctness gate) |
| `msrv` | ubuntu | `cargo check` on the declared MSRV (`rust-version`) |
| `dual-build` | ubuntu | byte-identical release builds across two build invocations |
| `macos` | macos | test + release build + package/clean-install smoke |
| `windows` | windows | experimental test + release build (`continue-on-error`) |

The documention is **also** deployed by
[`.github/workflows/docs.yml`](https://github.com/joe-broadhead/trace-vault/blob/main/.github/workflows/docs.yml)
to GitHub Pages on `main`; the `docs` job above is the required correctness
check, the workflow is the deployment.

## Local equivalents

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
./scripts/version_check.sh
./scripts/check_action_pins.sh
mkdocs build --strict
```

`make ci` runs the core subset (`fmt lint test version-check smoke conformance`),
and `make smoke` runs the CLI end-to-end path.

## Reproducing the expensive gates

```sh
SOAK_CYCLES=20 TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/soak.sh
TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/dogfood-qualify.sh /tmp/dogfood.json
TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/rc-drills.sh /tmp/rc-drills.json
./scripts/dual-build-compare.sh /tmp/dual-build.json
```

## Toolchain

The pinned dev toolchain is in `rust-toolchain.toml`; the declared minimum is the
workspace `rust-version`. Keep the `msrv` job's toolchain in `ci.yml` in sync with
that value.
