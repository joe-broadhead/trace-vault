# Development commands (does not hide toolchain; rust-toolchain.toml pins the compiler)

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
    cargo build --locked -p tv-cli
    rm -rf /tmp/tv-smoke-vault
    cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault init
    cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault status
    cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault ingest --root fixtures
    cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault verify
    cargo run --locked -p tv-cli -- conformance

deny:
    cargo deny check licenses bans sources advisories

ci: fmt-check clippy test smoke deny


# Private RC artifacts (never changes GitHub visibility)
release-candidate:
    ./scripts/release-candidate.sh

sbom:
    python3 scripts/generate-sbom.py > dist/sbom.spdx.json

notices:
    ./scripts/generate-third-party-notices.sh

soak:
    ./scripts/soak.sh

dogfood:
    ./scripts/dogfood-qualify.sh

sign:
    ./scripts/sign-release.sh

fault-kill:
    ./scripts/fault-kill-harness.sh

fixture-accounting:
    ./scripts/fixture-accounting.sh

dual-build:
    ./scripts/dual-build-compare.sh

qualify: test dogfood soak fault-kill fixture-accounting
    @echo "qualification scripts complete (alpha; not RC)"
