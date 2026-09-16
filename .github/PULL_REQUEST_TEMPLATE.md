## Summary

<!-- What changes, and why. Link an issue if there is one. -->

## Type of change

- [ ] Bug fix
- [ ] New feature / provider
- [ ] Refactor / internal cleanup
- [ ] Documentation
- [ ] CI / release engineering

## Checklist

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `cargo deny check`
- [ ] `./scripts/version_check.sh`
- [ ] `./scripts/check_action_pins.sh`
- [ ] `mkdocs build --strict` if docs, `README.md`, or `mkdocs.yml` changed
- [ ] `CHANGELOG.md` updated under `## [Unreleased]` if user-visible

## Invariants (see `AGENTS.md`)

- [ ] Native provider stores are still only ever read (never written)
- [ ] No observed record becomes silently invisible (quarantine/partial is explicit)
- [ ] Derived layers remain rebuildable byte-for-byte from raw/canonical
- [ ] No new network calls, telemetry, or hidden environment variables

## Testing

<!-- What you actually ran, and what it showed. For a bug fix, prefer a test
that fails against the pre-fix code -- state that you confirmed it does. -->

## Notes

<!-- Anything deliberately left out of scope, accepted risks, or follow-ups. -->
