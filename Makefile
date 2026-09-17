SHELL := /bin/bash

.PHONY: build test lint fmt docs docs-serve clean ci version-check smoke conformance deps regression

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

docs:
	python3 -m pip install -q -r docs/requirements.txt
	mkdocs build --strict

docs-serve:
	python3 -m pip install -q -r docs/requirements.txt
	mkdocs serve

smoke:
	cargo build --locked -p tv-cli
	rm -rf /tmp/tv-smoke-vault
	cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault init
	cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault ingest --root fixtures
	cargo run --locked -p tv-cli -- --vault /tmp/tv-smoke-vault verify

conformance:
	cargo run --locked -p tv-cli -- conformance

deps:
	@./scripts/check_deps.sh

regression:
	./scripts/regression-jsonl-rewrite.sh

clean:
	cargo clean
	rm -rf site .venv

ci: fmt lint test version-check smoke conformance deps regression
	@echo "ci ok"
