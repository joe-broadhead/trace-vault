# Release Gate Checklist

Every release PR targeting `master` must satisfy:

- [ ] `make ci` green locally (thin C LOC `< 1,000`, strict `-Werror`, `blood check --all-errors`, native + `--asan` + `--ubsan` tests, `--strip-blame` release build, zero-network `make seal`, `12/12` conformance, smoke check).
- [ ] `docs & hygiene` green (pinned GitHub Actions SHAs, no remote pipe-to-shell, version consistency, `mkdocs build --strict`).
- [ ] Both required CI jobs green: `blood (ubuntu-latest)` and `blood (macos-latest)`.
- [ ] Benchmark parity check via `bench/compare.py` passes output, context-pack SHA-256, backup manifest/blob SHA-256, and redaction assertions.
- [ ] `VERSION`, `tv/package.blood`, and `tv/domain.blood` `TV_VERSION` match.
