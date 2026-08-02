# Platform qualification matrix (v1.0.0)

| Platform | Arch | CI | Package | Status |
|----------|------|-----|---------|--------|
| Linux | x86_64 (ubuntu-latest) | yes | tar.gz via RC script | **supported** |
| macOS | aarch64 / x86_64 | yes | tar.gz via RC script | **supported** |
| Windows | x86_64 | experimental job | not first-class | **experimental** |

Freeze tip for this matrix: record SHA in Linear JOE-2175 / S3 freeze issue when tagging.

Branch protection: `docs/release/BRANCH_PROTECTION.md` (required checks: `test`, `msrv`, `dual-build`, `macos`).

## Install from artifact

```sh
tar -xzf trace-vault-1.0.0-<triple>.tar.gz
./trace-vault-1.0.0/bin/trace-vault --help
# optional: install completions from repo crates/tv-cli/completions
```

## Clean-machine smoke

```sh
./scripts/clean-install-smoke.sh /path/to/archive.tar.gz
```
