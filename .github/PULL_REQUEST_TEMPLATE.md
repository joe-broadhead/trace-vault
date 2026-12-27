## Summary

<!-- What changes, and why. Link an issue if there is one. -->

## Type of change

- [ ] Bug fix
- [ ] New feature / provider
- [ ] Refactor / internal cleanup
- [ ] Documentation
- [ ] CI / release engineering

## Checklist

- [ ] `make check` (C shim LOC `< 1,000`, strict `clang -Werror`, `blood check --all-errors`)
- [ ] `make test` (`TRACE_VAULT_FIXTURES_DIR=$PWD/fixtures/providers blood test --timeout 180 --all-errors`)
- [ ] `make sanitize` (`blood test --dev --asan` and `blood test --dev --ubsan`)
- [ ] `make seal && make conformance && make smoke` (release `--strip-blame` build, zero network symbols)
- [ ] `./scripts/version_check.sh`
- [ ] `./scripts/check_action_pins.sh`
- [ ] `mkdocs build --strict` if docs, `README.md`, or `mkdocs.yml` changed
- [ ] `CHANGELOG.md` updated under `## [Unreleased]` if user-visible

## Invariants (see `AGENTS.md`)

- [ ] Native provider stores are still only ever read (never written)
- [ ] No observed record becomes silently invisible (quarantine/partial is explicit)
- [ ] Derived layers remain rebuildable byte-for-byte from raw/canonical
- [ ] Zero `.Net` capability and zero network symbols (`make seal`), no telemetry, no hidden environment variables
- [ ] `tv/c/` thin C shim remains strictly `< 1,000` lines (`.c` + `.h`) with zero hand-rolled cryptography

## Testing

<!-- What you actually ran, and what it showed. For a bug fix, prefer a test
that fails against the pre-fix code -- state that you confirmed it does. -->

## Notes

<!-- Anything deliberately left out of scope, accepted risks, or follow-ups. -->
