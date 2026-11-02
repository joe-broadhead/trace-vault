# Install

trace-vault is one binary, `trace-vault`. It needs no service, account or
network connection.

## Platforms

| Platform | Target | Release archive | Status |
|----------|--------|-----------------|--------|
| macOS (Apple silicon) | `aarch64-apple-darwin` | yes | supported |
| Linux | `x86_64-unknown-linux-gnu` | yes | supported |
| macOS (Intel) | `x86_64-apple-darwin` | no; build from source | supported |
| Windows | `x86_64-pc-windows-msvc` | no; build from source | experimental |

The Linux binary links against the glibc of the `ubuntu-latest` runner that
built it. On an older distribution, build from source. On Windows,
`enroll --commit` installs no scheduled job, and file permissions are not
restricted the way they are on Unix.

## From a release

Each [GitHub release](https://github.com/joe-broadhead/trace-vault/releases)
has an archive per platform, `trace-vault-<version>-<target>.tar.gz`, and a
`SHA256SUMS` file signed in CI with [Sigstore cosign](https://docs.sigstore.dev/)
(keyless).

### Verifying a download

Install [cosign](https://docs.sigstore.dev/cosign/system_config/installation/),
download the archive, `SHA256SUMS` and `SHA256SUMS.bundle` from the release,
then:

```sh
v=1.2.3-beta.1          # the release you downloaded, without the leading v
cosign verify-blob \
  --bundle SHA256SUMS.bundle \
  --certificate-identity "https://github.com/joe-broadhead/trace-vault/.github/workflows/release.yml@refs/tags/v$v" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  SHA256SUMS
shasum -a 256 --ignore-missing -c SHA256SUMS      # Linux: sha256sum --ignore-missing -c SHA256SUMS
```

The certificate identity pins the signature to this repository's release
workflow running for that exact tag. Releases made before cosign signing
(`v1.0.0-beta.1`) carry detached `.sig` files made with a key that was never
published, so they cannot be verified this way.

### Installing the binary

```sh
tar -xzf "trace-vault-$v-<target>.tar.gz"
install -m 0755 "trace-vault-$v/bin/trace-vault" ~/.local/bin/   # any directory on your PATH
trace-vault --version
```

The archive also holds the README, changelog and security policy (`docs/`),
licences and third-party notices (`licenses/`), an SBOM (`sbom/`), shell
completions (`share/completions/`), `PROVENANCE.json` and a `SHA256SUMS` of
its own contents.

## From source

You need Rust 1.85 or newer (the minimum supported version).
`rust-toolchain.toml` pins the toolchain the project is developed with; with
`rustup`, that toolchain is installed on the first build.

```sh
git clone https://github.com/joe-broadhead/trace-vault
cd trace-vault
cargo install --locked --path crates/tv-cli    # installs trace-vault into ~/.cargo/bin
trace-vault --version
```

To build without installing: `cargo build --locked --release`, then run
`./target/release/trace-vault`.

## Check the install

```sh
trace-vault conformance     # runs every adapter against its built-in synthetic fixtures; exit 0
trace-vault adapters        # lists the providers this build reads
```

Neither command opens a vault or reads any session.

## Shell completions

```sh
trace-vault completions bash > ~/.local/share/bash-completion/completions/trace-vault
trace-vault completions zsh  > "${fpath[1]}/_trace-vault"
trace-vault completions fish > ~/.config/fish/completions/trace-vault.fish
```

## Uninstall

```sh
trace-vault unenroll           # if you enrolled: removes the scheduled job and the policy
rm ~/.local/bin/trace-vault    # or: cargo uninstall tv-cli
rm -rf ~/.trace-vault          # deletes the vault and everything in it
```

Deleting the vault does not touch your agents' own session files. If you
moved the encryption key out of the vault, remove that file or keychain item
yourself.

Next: [Quickstart](quickstart.md).
