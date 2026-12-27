.PHONY: check test build smoke conformance ci

check:
	clang -fsyntax-only -Wall -Wextra -Wformat=2 tv/tv_crypto.c tv/tv_json.c tv/tv_store.c tv/tv_adapters.c tv/tv_ingest.c
	blood check

test:
	TRACE_VAULT_FIXTURES_DIR=$(PWD)/fixtures/providers blood test --timeout 180 --all-errors

build:
	blood build --release --opt z --lto full tv.main -o tv/trace-vault

conformance: build
	./tv/trace-vault conformance fixtures/providers

smoke: build
	rm -rf /tmp/tv-smoke
	./tv/trace-vault --vault /tmp/tv-smoke init
	./tv/trace-vault --vault /tmp/tv-smoke --json ingest --root fixtures/providers
	./tv/trace-vault --vault /tmp/tv-smoke --json search fixture
	rm -rf /tmp/tv-smoke

ci: check test conformance smoke
