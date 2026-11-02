# Releasing

No script or workflow in this repository changes repository settings or
visibility.

## Versioning

- `VERSION` is the single source of truth. It is [SemVer](https://semver.org/):
  `X.Y.Z` for a release, or `X.Y.Z-alpha.N`, `X.Y.Z-beta.N` or `X.Y.Z-rc.N` for
  a pre-release.
- The workspace `Cargo.toml` `version` must equal `VERSION`, so
  `trace-vault --version` reports exactly the version being released.
  `Cargo.lock` must agree too.
- Between releases, user-visible changes collect under `## [Unreleased]` in
  `CHANGELOG.md` ([Keep a Changelog](https://keepachangelog.com/en/1.1.0/)).
  A release needs a `## [<VERSION>]` section; the GitHub release body is
  generated from it (`scripts/release-notes.sh`).
- `scripts/version_check.sh` checks that `VERSION`, the manifests and
  `Cargo.lock` agree, and that `CHANGELOG.md` has a section for `VERSION` or
  an `[Unreleased]` section. With `--tag <tag>` (the release workflow) it
  requires the `## [<VERSION>]` section and a tag of exactly `v` + `VERSION`.
- The workspace `rust-version` is the declared MSRV; CI checks it in the `msrv` job.

## Tag scheme

A tag is always `v` followed by `VERSION`.

| `VERSION` | Tag | GitHub release |
|-----------|-----|----------------|
| `X.Y.Z-alpha.N` | `vX.Y.Z-alpha.N` | draft pre-release |
| `X.Y.Z-beta.N` | `vX.Y.Z-beta.N` | draft pre-release |
| `X.Y.Z-rc.N` | `vX.Y.Z-rc.N` | draft pre-release |
| `X.Y.Z` | `vX.Y.Z` | draft release |

## Cutting a release

1. On a branch, set the version and refresh the lockfile:

    ```sh
    v=1.2.3-beta.1                 # the version being released
    echo "$v" > VERSION
    perl -0pi -e "s/^version = \".*\"/version = \"$v\"/m" Cargo.toml   # [workspace.package]
    cargo update --workspace       # rewrites only the workspace crates in Cargo.lock
    ```

2. In `CHANGELOG.md`, rename `## [Unreleased]` to
   `## [<version>] — <YYYY-MM-DD>` and start a new, empty `## [Unreleased]`
   above it.
3. Run `./scripts/version_check.sh`, open a pull request, and merge it once CI
   is green.
4. Tag the merge commit and push the tag:

    ```sh
    git tag -a "v$v" -m "trace-vault $v"
    git push origin "v$v"
    ```

5. `.github/workflows/release.yml` then, on Linux and macOS:
    - refuses a tag that does not match `VERSION`, or a `SECURITY.md` or
      `CODE_OF_CONDUCT.md` that still has a `MAINTAINER-CONTACT` placeholder;
    - runs `scripts/release-candidate.sh` (tests, clippy, fmt, release build,
      smoke, fixture soak, SBOM, provenance, checksums). The release build
      (`scripts/lib/release.sh`) maps the cargo home to `/cargo`, the checkout
      to `.`, the toolchain's `rust-src` to `/rustc/<commit>` and the rest of
      its sysroot to `/rustc-sysroot`, for Rust and for the C code build
      scripts compile. The script fails if the binary still names the build
      host's home directory or checkout, or carries a `TRACE_VAULT_INJECT`
      test hook, and prints each string that matched;
    - runs `scripts/clean-install-smoke.sh`, which also fails if the archive
      holds any file outside the release file list;
    - signs each archive with Sigstore cosign, keyless;
    - signs one `SHA256SUMS` over every asset, and opens a **draft** GitHub
      release with the notes from `CHANGELOG.md`.
6. Read the draft release, then publish it by hand.

A manual run of `release.yml` (`workflow_dispatch`) is a dry run. It builds and
gates the archives and uploads them as workflow artifacts, but signs nothing
and creates no release. Keyless signing records the repository, workflow and
commit in the public Rekor transparency log, so only a tag push signs.

## What a release contains

Each archive, `trace-vault-<version>-<target>.tar.gz`, holds one
`trace-vault-<version>/` directory with exactly:

- `bin/trace-vault` — the release binary
- `docs/` — `README.md`, `CHANGELOG.md`, `SECURITY.md`, `SUPPORT.md`, and
  `contracts/context-pack.v1.schema.json`
- `licenses/` — `LICENSE-APACHE`, `LICENSE-MIT`, and `THIRD_PARTY_NOTICES.md`,
  generated at build time for that target: every dependency, with the licence
  and notice files each crate ships
- `sbom/sbom.spdx.json` — SPDX-lite SBOM
- `share/completions/` — bash, zsh and fish completions
- `PROVENANCE.json` — version, git SHA, toolchain, target triple, build time
- `SHA256SUMS` — checksums of the files above

The GitHub release attaches, per platform, the archive, its `.sha256`, and its
cosign `.bundle`. It also attaches `SOURCE_SHA` (the commit built), and
`SHA256SUMS` with `SHA256SUMS.bundle`, which cover every other asset.

## Platforms and verification

Release archives are built for `aarch64-apple-darwin` and
`x86_64-unknown-linux-gnu`. The platform table and the steps users follow to
verify a download are in [Install](../getting-started/install.md#verifying-a-download).
Detached `.sig` files on releases made before cosign signing were made with a
key that was never published, so they cannot be verified.

## Building locally

```sh
SOAK_CYCLES=10 ./scripts/release-candidate.sh
./scripts/clean-install-smoke.sh dist/trace-vault-*-*.tar.gz
```

A local archive is unsigned. Use it for testing, not for distribution.

## Documentation site

`.github/workflows/docs.yml` deploys the site to GitHub Pages on every push to `master` that touches the
docs. Nothing else deploys it.
