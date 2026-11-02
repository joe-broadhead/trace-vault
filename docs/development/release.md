# Release process

No script or workflow in this repository changes repository settings or
visibility.

## Versioning

- `VERSION` is the single source of truth (semver `x.y.z`).
- `scripts/version_check.sh` enforces `VERSION` ↔ workspace `Cargo.toml` ↔ crate
  manifests ↔ `CHANGELOG.md` (a `## [x.y.z]` heading must exist).
- The workspace `rust-version` is the declared MSRV; CI checks it in the `msrv` job.

## Tag scheme

| Tag | Meaning |
|-----|---------|
| `vX.Y.Z-alpha.N` | internal alpha |
| `vX.Y.Z-beta.N` | current beta (e.g. `v1.0.0-beta.1`) |
| `vX.Y.Z-rc.N` | release candidate |
| `vX.Y.Z` | release |

`.github/workflows/release-candidate.yml` triggers on these tags (and
`workflow_dispatch`) and runs `scripts/release-candidate.sh` on Linux + macOS.

## What a candidate produces

`scripts/release-candidate.sh` writes `dist/trace-vault-<version>/`:

- `bin/trace-vault` — release binary
- `docs/` — README, CHANGELOG, license, support/governance docs, security,
  providers, runbooks, ADRs, architecture, vision, glossary
- `licenses/` — Apache-2.0, MIT, third-party notices
- `sbom/sbom.spdx.json` — SPDX-lite SBOM
- `PROVENANCE.json` — git SHA, toolchain, target triple, build time
- `SHA256SUMS` + per-artifact `.sha256` and detached `.sig`

## Gates

A candidate is only shippable when [CI](ci.md) is green on the tagged commit.

## Build locally

```sh
SOAK_CYCLES=10 ./scripts/release-candidate.sh
./scripts/sign-release.sh          # detached signatures
./scripts/clean-install-smoke.sh dist/trace-vault-*-*.tar.gz
```
