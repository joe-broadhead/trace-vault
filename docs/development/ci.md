# CI

CI is defined in [`.github/workflows/ci.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/ci.yml).
It runs on every push to `master` and every pull request. All third-party
actions are pinned to a full commit SHA (`scripts/check_action_pins.sh` enforces
this), and the workflow requests only `contents: read`.

## Jobs

| Job | Runner | What it proves |
|-----|--------|----------------|
| `test` | ubuntu | The full Linux gate set — fmt/clippy, version/pin/dep checks, tests, CLI smoke, SBOM, `cargo deny`, soak, dogfood, fixture accounting, kill harness, and RC/backup drills (see the workflow) |
| `docs` | ubuntu | `mkdocs build --strict` (the site correctness gate) |
| `msrv` | ubuntu | `cargo check` on the declared MSRV (`rust-version`) |
| `dual-build` | ubuntu | byte-identical release builds across two build invocations |
| `macos` | macos | test + release build + package/clean-install smoke |
| `windows` | windows | experimental test + release build (`continue-on-error`) |

The documentation is **also** deployed by
[`.github/workflows/docs.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/docs.yml)
to GitHub Pages on every push to `master`. A later public visibility change
deploys once more. Private dogfood counts and the ship-track status page
are excluded from that site. The `docs` job above is the required
correctness check, and the workflow is the deployment.

## Local equivalents

`make ci` runs the core gate set (see the `ci` target in the `Makefile`),
and `make smoke` runs the CLI end-to-end path. The exact command list is the
[high-signal commands](agents.md) block on the Agents page.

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
