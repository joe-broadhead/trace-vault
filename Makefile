.PHONY: check c-loc test sanitize build seal conformance smoke ci

C_INC := $(shell test -d /opt/homebrew/include && echo -I/opt/homebrew/include)

c-loc:
	@total=$$(cat tv/c/*.c tv/c/*.h | wc -l | tr -d ' '); \
	echo "C shim LOC (.c + .h): $$total"; \
	test "$$total" -lt 1000

check: c-loc
	clang -fsyntax-only -Wall -Wextra -Wformat=2 -Wshadow -Wconversion \
		-Wstrict-prototypes -Wmissing-prototypes -Wundef -Werror \
		$(C_INC) -Itv/c tv/c/*.c
	blood check --all-errors

test:
	TRACE_VAULT_FIXTURES_DIR=$(PWD)/fixtures/providers blood test --timeout 180 --all-errors

sanitize:
	TRACE_VAULT_FIXTURES_DIR=$(PWD)/fixtures/providers blood test --dev --asan --timeout 180
	TRACE_VAULT_FIXTURES_DIR=$(PWD)/fixtures/providers blood test --dev --ubsan --timeout 180
	TRACE_VAULT_FIXTURES_DIR=$(PWD)/fixtures/providers blood test --dev --tsan --timeout 180

build:
	blood build --release --opt z --lto full --strip-blame tv.main -o tv/trace-vault

seal: build
	@bash scripts/check_seal.sh tv/trace-vault

conformance: build
	./tv/trace-vault --json conformance fixtures/providers

smoke: build
	@work=$$(mktemp -d); trap 'rm -rf "$$work"' EXIT; \
	./tv/trace-vault --vault "$$work/v" init; \
	./tv/trace-vault --vault "$$work/v" --json ingest --root fixtures/providers; \
	verify_rc=0; verify_json=$$(./tv/trace-vault --vault "$$work/v" --json verify) || verify_rc=$$?; \
	printf '%s\n' "$$verify_json" | python3 scripts/check_verify_json.py "$$verify_rc"; \
	./tv/trace-vault --vault "$$work/v" --json doctor; \
	./tv/trace-vault --vault "$$work/v" --json search fixture; \
	./tv/trace-vault --vault "$$work/v" context-pack --native-session pi:latest --format json >/dev/null

ci: check test sanitize seal conformance smoke
