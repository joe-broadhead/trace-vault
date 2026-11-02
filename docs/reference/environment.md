# Environment

Every environment variable the `trace-vault` binary reads is listed here. A
test fails when the code reads a `TRACE_VAULT_*` variable this page does not
name, so there are no hidden switches.

## trace-vault

| Variable | Read by | Meaning |
|---|---|---|
| `TRACE_VAULT_DIR` | every command | The default for `--vault`. Without it the vault is `~/.trace-vault`. |
| `TRACE_VAULT_KEY_FILE` | any command that decrypts | Load the encryption key from this file instead of the vault's configured source, for one process. The key must match the fingerprint pinned in the vault, or the command fails closed. `encrypt-key --status` reports when it is in use. See [Encryption](../guides/encryption.md). |

### Test builds only

`TRACE_VAULT_INJECT_COMMIT_FAIL` and `TRACE_VAULT_INJECT_COMMIT_FAIL_AFTER`
make batch commits fail, for crash tests. Only a build with the `tv-store`
cargo feature `fault-inject` compiles them; release builds ignore both.

## System

| Variable | Read by | Meaning |
|---|---|---|
| `HOME`, then `USERPROFILE` | every command | The home directory: the default vault path, the roots `enroll` and `context-pack --refresh` look for, and the `~` in recorded paths. |
| `HERMES_HOME` | `context-pack --refresh` | An extra Hermes root, used when it is a directory other than the home directory or `/`. |
| `HARNESS_RELAY_BOTS_DIR` | `enroll --include-bots`, `context-pack --refresh` | The harness-relay bot profiles directory, instead of `~/.harness-relay/bots`. |
| `USER`, `USERNAME`, `HOSTNAME`, `COMPUTERNAME` | `discover` and the commands that ingest | Recorded in the vault's installation row as descriptive metadata (falling back to `/etc/hostname`). They are not part of any identity. |
| `TMPDIR` | `conformance` | Where the conformance suite writes its temporary fixture copies. |

## Scripts and tests

The scripts under `scripts/` and the test suite read these. The binary does
not.

| Variable | Script | Meaning |
|---|---|---|
| `TRACE_VAULT_BIN` | most scripts | The binary to test. Default `target/release/trace-vault`. |
| `SOAK_CYCLES`, `SOAK_VAULT`, `SOAK_REPORT` | `soak.sh` | Number of cycles, the vault to use, and where to write the report. |
| `FAULT_REPORT` | `fault-kill-harness.sh` | Where to write the report. |
| `TARGET_TRIPLE` | `release-candidate.sh` | The target to build. Default: the host. |
| `GITHUB_REPOSITORY` | `release-notes.sh` | The repository named in the signing identity. |
| `TMPDIR` | scripts that make temporary vaults | Where they are created. |
| `UPDATE_GOLDEN` | `cargo test -p tv-ingest --test context_pack_contract` | Rewrite the committed golden Context Pack instead of comparing against it. |
