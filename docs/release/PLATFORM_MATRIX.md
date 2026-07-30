# Platform qualification matrix

| Platform | Arch | CI | Package | Status |
|----------|------|-----|---------|--------|
| Linux | x86_64 (ubuntu-latest) | yes | tar.gz via RC script | **supported** |
| macOS | aarch64 / x86_64 | yes | tar.gz via RC script | **supported** |
| Windows | x86_64 | experimental job | not first-class | **experimental** |

## Install from artifact

```sh
tar -xzf trace-vault-0.1.0-rc.1-<triple>.tar.gz
./trace-vault-0.1.0-rc.1/bin/trace-vault --help
# optional: install completions from repo crates/tv-cli/completions
```

## Clean-machine smoke

```sh
./scripts/clean-install-smoke.sh /path/to/archive.tar.gz
```
