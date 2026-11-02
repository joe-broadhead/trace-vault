# Development commands (does not hide toolchain; rust-toolchain.toml pins the compiler)
# `just ci` and `make ci` run the same gate set.

default:
    @just --list

build:
    cargo build --locked

release:
    cargo build --locked --release

test:
    cargo test --locked --workspace

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

clippy:
    cargo clippy --locked --workspace --all-targets -- -D warnings

conformance:
    cargo run --locked -p tv-cli -- conformance

smoke:
    ./scripts/smoke.sh

version-check:
    ./scripts/version_check.sh

pins:
    ./scripts/check_action_pins.sh

deps:
    ./scripts/check_deps.sh

regression:
    ./scripts/regression-jsonl-rewrite.sh

tooling-test:
    ./scripts/test-release-tooling.sh

deny:
    cargo deny check licenses bans sources advisories

ci: fmt-check clippy test version-check pins deps tooling-test smoke regression deny


# Release archive for this host (unsigned; .github/workflows/release.yml signs)
release-candidate:
    ./scripts/release-candidate.sh

sbom:
    mkdir -p dist
    python3 scripts/generate-sbom.py > dist/sbom.spdx.json

notices:
    ./scripts/generate-third-party-notices.sh

soak:
    ./scripts/soak.sh

dogfood:
    ./scripts/dogfood-qualify.sh

fault-kill:
    ./scripts/fault-kill-harness.sh

fixture-accounting:
    ./scripts/fixture-accounting.sh

dual-build:
    ./scripts/dual-build-compare.sh

qualify: test dogfood soak fault-kill fixture-accounting
    @echo "qualification scripts complete"
