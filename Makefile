SHELL := /bin/bash

.PHONY: build test lint fmt docs docs-serve clean ci version-check pins smoke conformance deps regression tooling-test deny

build:
	cargo build --locked --release -p tv-cli

test:
	cargo test --workspace --locked

lint:
	cargo clippy --workspace --all-targets --locked -- -D warnings

fmt:
	cargo fmt --all -- --check

version-check:
	@./scripts/version_check.sh

pins:
	@./scripts/check_action_pins.sh

docs:
	python3 -m pip install -q -r docs/requirements.txt
	mkdocs build --strict

docs-serve:
	python3 -m pip install -q -r docs/requirements.txt
	mkdocs serve

smoke:
	./scripts/smoke.sh

conformance:
	cargo run --locked -p tv-cli -- conformance

deps:
	@./scripts/check_deps.sh

regression:
	./scripts/regression-jsonl-rewrite.sh

tooling-test:
	./scripts/test-release-tooling.sh

deny:
	@command -v cargo-deny >/dev/null || { echo "cargo-deny is not installed: cargo install --locked cargo-deny"; exit 1; }
	cargo deny check licenses bans sources advisories

clean:
	cargo clean
	rm -rf site .venv

# `just ci` runs the same set. smoke includes conformance.
ci: fmt lint test version-check pins deps tooling-test smoke regression deny
	@echo "ci ok"
