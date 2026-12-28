# Release process

!!! danger "Visibility is a human decision"
    `trace-vault` visibility and public release authorization remain strictly
    human decisions. No workflow in this repository changes repository settings
    (CI requests only `contents: read`).

## Versioning

- `VERSION` is the single source of truth (semver `x.y.z`).
- `scripts/version_check.sh` enforces `VERSION` ↔ `tv/package.blood` (`version`)
  ↔ `tv/domain.blood` (`TV_VERSION`).
- `workspace.blood` pins `toolchain: "0.0.25"`; keep `.github/workflows/ci.yml`
  in sync (installer commit and SHA-256).

## Tag scheme

| Tag | Meaning |
|-----|---------|
| `vX.Y.Z-alpha.N` | internal alpha |
| `vX.Y.Z-beta.N` | beta |
| `vX.Y.Z-rc.N` | release candidate |
| `vX.Y.Z` | release |
| `rust-archive-9431342` | historical Rust `1.0.0` snapshot (branch `rust-archive`) |

## Build and sign locally

```sh
make ci                                           # full local gate + tv/trace-vault
./scripts/version_check.sh
./scripts/check_action_pins.sh
./scripts/sign-release.sh dist                    # detached OpenSSL SHA-256 signatures
./scripts/clean-install-smoke.sh <archive.tar.gz> # archive binary smoke check
```

## Gates

A release candidate is only shippable when the documented gates pass:

- [CI](ci.md) green on the commit (`blood (ubuntu-latest)`, `blood (macos-latest)`, `docs & hygiene`).
- [RC gate](../release/RC_GATE.md) checklist satisfied.
- [Soak](../release/SOAK.md) fixture soak verified.
- [Platform matrix](../release/PLATFORM_MATRIX.md) updated.
- [Status](../release/STATUS.md) reflects the current Blood `0.0.25` line.
- [Branch protection](../release/BRANCH_PROTECTION.md) respected.
- [Sole-archive policy](../release/V1_SOLE_ARCHIVE_DECISION.md) preserved.

## After approval

Once a release is authorized, tag the reviewed commit (`vX.Y.Z`) to trigger
[`.github/workflows/release.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/release.yml)
(secretless `build` matrix with `lld` LTO, `check_seal.sh`, `clean-install-smoke.sh`,
then `publish` job generating `SHA256SUMS.txt`, running `actions/attest-build-provenance`,
and creating the GitHub Release without `--clobber`). Keep `RELEASE_NOTES.md`
and `CHANGELOG.md` updated. `.github/workflows/docs.yml` deploys the MkDocs site
on every push to `master`. Historical Rust `1.0.0` release evidence remains on
branch `rust-archive` (tag `rust-archive-9431342`).
