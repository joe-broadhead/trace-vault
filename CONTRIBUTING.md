# Contributing to trace-vault

Thanks for helping. trace-vault reads the session history that coding agents
keep on people's machines, so two rules come first:

- **Never put real session data, a vault, secrets or personal paths** in an
  issue, pull request, fixture or test. Use synthetic fixtures.
- **Report security problems privately.** See
  [SECURITY.md](https://github.com/joe-broadhead/trace-vault/blob/master/SECURITY.md).

Everyone taking part follows the
[Code of Conduct](https://github.com/joe-broadhead/trace-vault/blob/master/CODE_OF_CONDUCT.md).

## Principles
- Prefer small, evidenced changes over broad rewrites.
- Never mutate native provider stores.
- Do not claim provider support without fixtures + conformance.
- A bug fix comes with a test that fails without it.

## Workflow
1. Fork the repository and branch from `master`.
2. Make the change, with tests and docs for any behaviour it changes.
3. Run the gate: `make ci` (or `just ci`). It runs fmt, clippy, the tests, the
   version, action-pin and dependency checks, the release-tooling self-test,
   the CLI smoke, the JSONL regression and `cargo deny`
   (`cargo install --locked cargo-deny`).
4. If you changed `docs/`, `mkdocs.yml` or a page the site includes, run
   `make docs` (`mkdocs build --strict`).
5. Add a `CHANGELOG.md` entry under `## [Unreleased]` for anything a user would
   notice.
6. Open a pull request and fill in the template. `master` requires the `test`,
   `msrv`, `dual-build` and `macos` CI checks.

## Evidence gates
- Claim matrix: `docs/architecture/CLAIM_MATRIX.md`
- CI jobs and the scripts behind them (soak, dogfood qualification, kill
  harness, drills): `docs/development/ci.md`

## Adding a provider
See [`docs/providers/ADAPTER_AUTHORING.md`](https://github.com/joe-broadhead/trace-vault/blob/master/docs/providers/ADAPTER_AUTHORING.md).

## Architecture decisions
Record ADRs under `docs/adr/`.

## Releases
Maintainers cut releases as described in `docs/development/release.md`.

## License
Unless you explicitly state otherwise, any contribution you intentionally submit
for inclusion in trace-vault, as defined in the Apache-2.0 license, is
dual-licensed as Apache-2.0 OR MIT, without any additional terms or conditions.
