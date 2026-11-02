# CI

CI is defined in [`.github/workflows/ci.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/ci.yml).
It runs on every push to `master` and every pull request. All third-party
actions are pinned to a full commit SHA (`scripts/check_action_pins.sh` enforces
this), checkouts do not persist the job token, and the workflow requests only
`contents: read`.

## Jobs

| Job | Runner | What it proves |
|-----|--------|----------------|
| `test` | ubuntu | The full Linux gate set — fmt/clippy, version/pin/dep checks, the release-tooling self-test, tests, CLI smoke, SBOM, `cargo deny`, soak, dogfood, fixture accounting, kill harness, and RC/backup drills (see the workflow) |
| `docs` | ubuntu | `mkdocs build --strict` (the site correctness gate) |
| `msrv` | ubuntu | `cargo check` on the declared MSRV (`rust-version`) |
| `dual-build` | ubuntu | byte-identical release builds across two build invocations |
| `macos` | macos | test + release build + package/clean-install smoke |
| `windows` | windows | experimental test + release build (`continue-on-error`) |

The documentation is **also** deployed by
[`.github/workflows/docs.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/docs.yml)
to GitHub Pages on every push to `master` that touches the docs. The `docs` job
above is the required correctness check, and that workflow is the deployment.
Releases are built and signed by `.github/workflows/release.yml`; see
[Release process](release.md).

## Local equivalents

`make ci` and `just ci` run the same gate set: fmt, clippy, tests, version,
action-pin and dependency-boundary checks, the release-tooling self-test, the
CLI smoke, the JSONL rewrite regression, and `cargo deny`. The exact command
list is the [high-signal commands](agents.md) block on the Agents page.

## Scripts

None of these scripts reads real agent history. The ones that need data
ingest the repository fixtures into a fresh temporary vault.

| Script | What it does |
|--------|--------------|
| `smoke.sh` | CLI end to end: init, status, ingest, verify, conformance, support bundle, rebuild |
| `version_check.sh` | `VERSION`, manifests, `Cargo.lock`, `CHANGELOG.md` (and `--tag`) agree |
| `check_action_pins.sh` | every third-party action is pinned to a commit SHA |
| `check_deps.sh` | `tv-domain`, `tv-store` and `tv-adapters` do not depend on the crates layered above them |
| `test-release-tooling.sh` | self-test for `version_check.sh`, `release-notes.sh` and the archive file list |
| `generate-sbom.py` | SPDX-lite SBOM from `cargo metadata` |
| `generate-third-party-notices.sh` | `THIRD_PARTY_NOTICES.md` from `cargo metadata`; `--with-texts` adds each crate's licence files |
| `soak.sh` | many incremental ingest/verify/rebuild cycles over the fixtures |
| `regression-jsonl-rewrite.sh` | a mid-file JSONL rewrite is quarantined, not double counted |
| `dogfood-qualify.sh` | init → ingest → backup → re-ingest → restore → soak, with a JSON report |
| `fixture-accounting.sh` | vault raw counts reconcile with an independent count of the fixtures |
| `fault-kill-harness.sh` | `kill -9` mid-ingest, then reopen, re-ingest and verify |
| `rc-drills.sh` | backup → restore → verify, and re-ingest after restore |
| `encrypted-backup-drill.sh` | the same with encryption on and an encrypted blob |
| `dual-build-compare.sh` | two release builds are byte-identical |
| `release-candidate.sh` | the release archive for this host (see [Release process](release.md)) |
| `clean-install-smoke.sh` | an archive's contents, checksums and binary, from a clean directory |
| `release-notes.sh` | a version's `CHANGELOG.md` section as the release body |

## Reproducing the expensive gates

```sh
SOAK_CYCLES=20 TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/soak.sh
TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/dogfood-qualify.sh /tmp/dogfood.json
TRACE_VAULT_BIN=./target/release/trace-vault ./scripts/rc-drills.sh /tmp/rc-drills.json
./scripts/dual-build-compare.sh /tmp/dual-build.json
```

## Toolchain

The pinned dev toolchain is in `rust-toolchain.toml`; the declared minimum is the
workspace `rust-version`. Keep the `msrv` job's toolchain in `ci.yml` in sync with
that value.
