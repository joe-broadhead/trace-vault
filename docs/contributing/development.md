# Development

How to build, test and check a change. The contribution workflow is in
[Contributing](contributing.md); rules for coding agents are in `AGENTS.md` at
the repository root.

## Toolchain

The minimum supported Rust is 1.85 (`rust-version` in `Cargo.toml`); CI checks
it in the `msrv` job. `rust-toolchain.toml` pins the toolchain used for
development and CI. Do not use std APIs stabilised after the MSRV.

## The gate

`make ci` and `just ci` run the same gate:

| Step | Command |
|---|---|
| Formatting | `cargo fmt --all -- --check` |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Tests | `cargo test --workspace --locked` |
| Version consistency | `./scripts/version_check.sh` |
| Action pins | `./scripts/check_action_pins.sh` |
| Crate dependency direction | `./scripts/check_deps.sh` |
| Release tooling self-test | `./scripts/test-release-tooling.sh` |
| CLI smoke (includes `conformance`) | `./scripts/smoke.sh` |
| JSONL rewrite regression | `./scripts/regression-jsonl-rewrite.sh` |
| Dependency policy | `cargo deny check licenses bans sources advisories` (`cargo install --locked cargo-deny`) |

If you changed `docs/`, `mkdocs.yml`, `README.md` or a root page the site
includes, also run `make docs` (`mkdocs build --strict`).

## Tests

```sh
cargo test --workspace --locked                      # everything except the timing budget
cargo test -p tv-store --test fault_injection        # one integration test file
cargo run -p tv-cli -- conformance                   # adapters against their fixtures
```

- Tests use temporary directories and synthetic fixtures only; none reads your
  home directory or real sessions.
- `tv-store`'s own tests turn on its `fault-inject` feature, which compiles
  the `TRACE_VAULT_INJECT_COMMIT_FAIL[_AFTER]` hooks. Release builds leave it
  off.
- `crates/tv-cli/src/docs_drift.rs` checks that the [CLI reference](../reference/cli.md),
  [exit codes](../reference/exit-codes.md) and [environment](../reference/environment.md)
  pages match the binary, and that every test the
  [claim matrix](../concepts/claim-matrix.md) cites exists. Update those pages
  in the same change as the code.
- The Context Pack golden file is regenerated with
  `UPDATE_GOLDEN=1 cargo test -p tv-ingest --test context_pack_contract`;
  review the diff.

### Scale budget

`tv-store`'s `scale_budgets` test asserts wall-clock time, so the default run
skips it. Run it on purpose, in release mode:

```sh
cargo test --release -p tv-store --test scale_budgets -- --ignored
```

| Scenario | Budget |
|---|---|
| Ingest 2,000 small JSON records | under 30 s (debug) |
| Rebuild derived projections for 2,000 events | under 30 s (debug) |

## CI

`.github/workflows/ci.yml` runs on every push to `master` and every pull
request. Every third-party action is pinned to a commit SHA, checkouts do not
keep the job token, and the workflow asks only for `contents: read`.

| Job | Runner | What it checks |
|---|---|---|
| `test` | Ubuntu | The gate above, plus the SBOM, an accelerated soak, the fixture qualification, fixture accounting, the kill harness and the backup and restore drills, against a release build |
| `docs` | Ubuntu | `mkdocs build --strict` |
| `msrv` | Ubuntu | `cargo check` on the minimum supported Rust |
| `dual-build` | Ubuntu | Two release builds are byte-identical and name no build-host path |
| `macos` | macOS (Apple silicon) | Tests, a release build, and the package smoke |
| `windows` | Windows | Tests and a release build; allowed to fail (experimental) |

`master` requires the `test`, `msrv`, `dual-build` and `macos` checks.
`.github/workflows/docs.yml` deploys this site to GitHub Pages from `master`;
`.github/workflows/release.yml` builds and signs releases
([Releasing](releasing.md)).

## Scripts

None of these reads real agent history. The ones that need data ingest the
repository fixtures into a fresh temporary vault. Most take the binary from
`TRACE_VAULT_BIN` (default `target/release/trace-vault`); see
[Environment](../reference/environment.md#scripts-and-tests).

| Script | What it does |
|--------|--------------|
| `smoke.sh` | The CLI end to end: init, status, ingest, verify, conformance, support bundle, rebuild |
| `version_check.sh` | `VERSION`, the manifests, `Cargo.lock` and `CHANGELOG.md` agree; with `--tag`, the tag too |
| `check_action_pins.sh` | Every third-party action is pinned to a commit SHA |
| `check_deps.sh` | `tv-domain`, `tv-store` and `tv-adapters` do not depend on crates above them |
| `test-release-tooling.sh` | Self-test for `version_check.sh`, `release-notes.sh`, the archive file list and the release binary's path check |
| `generate-sbom.py` | An SPDX-lite SBOM from `cargo metadata` |
| `generate-third-party-notices.sh` | `THIRD_PARTY_NOTICES.md` from `cargo metadata`; `--with-texts` adds each crate's licence files |
| `soak.sh` | Many incremental ingest, verify and rebuild cycles over the fixtures |
| `regression-jsonl-rewrite.sh` | A JSONL file rewritten mid-file is quarantined, not double counted |
| `dogfood-qualify.sh` | init, ingest, backup, re-ingest, restore and a short soak over the fixtures, with a JSON report |
| `fixture-accounting.sh` | The vault's raw counts match an independent count of the fixtures |
| `fault-kill-harness.sh` | `kill -9` during an ingest, then reopen, re-ingest and verify |
| `rc-drills.sh` | Backup, restore and verify, then re-ingest after the restore |
| `encrypted-backup-drill.sh` | The same with encryption on and an encrypted blob |
| `dual-build-compare.sh` | Two release builds, with the release build's flags, are byte-identical and name no build-host path |
| `release-candidate.sh` | The release archive for this host ([Releasing](releasing.md)) |
| `clean-install-smoke.sh` | An archive's file list, checksums and binary, from a clean directory |
| `release-notes.sh` | A version's `CHANGELOG.md` section as the release body |

Reproducing the expensive CI steps locally:

```sh
cargo build --locked --release
SOAK_CYCLES=20 ./scripts/soak.sh
./scripts/dogfood-qualify.sh /tmp/qualify.json
./scripts/rc-drills.sh /tmp/rc-drills.json
./scripts/dual-build-compare.sh /tmp/dual-build.json
```

## Layout

```text
crates/tv-domain/     pure contracts: ids, hashing, canonical and raw types, the Context Pack
crates/tv-adapters/   one adapter per provider, the registry, conformance suites
crates/tv-ingest/     discovery, JSONL cursors, SQLite snapshots, the pipeline
crates/tv-store/      schema and migrations, the commit engine, verify, export, security
crates/tv-cli/        the trace-vault binary: argument parsing and output only
fixtures/providers/   synthetic conformance fixtures, one directory per provider
docs/                 this site (mkdocs.yml)
scripts/              gates, drills and release tooling
```

Adding a provider: [Adapter authoring](adapter-authoring.md).
