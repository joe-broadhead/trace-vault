# Release process

No script or workflow in this repository changes repository settings or
visibility.

## Versioning

- `VERSION` is the single source of truth. It is [SemVer](https://semver.org/):
  `X.Y.Z` for a release, or `X.Y.Z-alpha.N`, `X.Y.Z-beta.N` or `X.Y.Z-rc.N` for
  a pre-release.
- The workspace `Cargo.toml` `version` must equal `VERSION`, so
  `trace-vault --version` reports exactly the version being released.
  `Cargo.lock` must agree too.
- `CHANGELOG.md` must have a `## [<VERSION>]` section. The GitHub release body
  is generated from it (`scripts/release-notes.sh`).
- `scripts/version_check.sh` enforces all of the above. With `--tag <tag>` it
  also checks that the tag is exactly `v` + `VERSION`.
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

2. In `CHANGELOG.md`, move the `## [Unreleased]` entries under
   `## [<version>] — <YYYY-MM-DD>`.
3. Run `./scripts/version_check.sh`, open a pull request, and merge it once CI
   is green.
4. Tag the merge commit and push the tag:

    ```sh
    git tag -a "v$v" -m "trace-vault $v"
    git push origin "v$v"
    ```

5. [`.github/workflows/release.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/release.yml)
   then, on Linux and macOS:
    - refuses a tag that does not match `VERSION`;
    - runs `scripts/release-candidate.sh` (tests, clippy, fmt, release build,
      smoke, fixture soak, SBOM, provenance, checksums);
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

## Platforms

| Platform | Target | Release archive | Status |
|----------|--------|-----------------|--------|
| macOS | `aarch64-apple-darwin` | yes | supported |
| Linux | `x86_64-unknown-linux-gnu` | yes | supported |
| macOS | `x86_64-apple-darwin` | no; build from source | supported |
| Windows | `x86_64-pc-windows-msvc` | no; CI test job only | experimental |

The Linux binary links against the glibc of the `ubuntu-latest` runner that
built it. On an older distribution, build from source.

## Verifying a download

Install [cosign](https://docs.sigstore.dev/cosign/system_config/installation/),
download the archive, `SHA256SUMS` and `SHA256SUMS.bundle` from the release,
then:

```sh
v=1.2.3-beta.1
cosign verify-blob \
  --bundle SHA256SUMS.bundle \
  --certificate-identity "https://github.com/joe-broadhead/trace-vault/.github/workflows/release.yml@refs/tags/v$v" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  SHA256SUMS
shasum -a 256 --ignore-missing -c SHA256SUMS      # Linux: sha256sum --ignore-missing -c SHA256SUMS
tar -xzf "trace-vault-$v-<target>.tar.gz"
./"trace-vault-$v"/bin/trace-vault --version
```

The certificate identity pins the signature to this repository's release
workflow running for that exact tag. Only releases built by `release.yml` are
signed this way. Detached `.sig` files on older pre-releases were made with a
key that was never published, so they cannot be verified.

## Building locally

```sh
SOAK_CYCLES=10 ./scripts/release-candidate.sh
./scripts/clean-install-smoke.sh dist/trace-vault-*-*.tar.gz
```

A local archive is unsigned, and its binary embeds paths from the machine that
built it (for example the cargo registry under your home directory). Use it for
testing, not for distribution.

## Documentation site

[`docs.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/docs.yml)
deploys the site to GitHub Pages on every push to `master` that touches the
docs. Nothing else deploys it.
