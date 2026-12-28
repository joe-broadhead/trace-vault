# CI

CI is defined in [`.github/workflows/ci.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/ci.yml).
It runs on every push to `master` and every pull request. All third-party
actions are pinned to a full commit SHA, and remote toolchain installers are
SHA-256 verified (`scripts/check_action_pins.sh` enforces both). The workflow
requests only `contents: read`.

## Jobs

| Job | Runner | What it proves |
|-----|--------|----------------|
| `blood (ubuntu-latest)` | ubuntu | `lld` + `binutils` (enables `--lto full` per Blood `#3422`), pinned Blood `0.0.25` install (SHA-256 verified), `tv/c/` LOC `< 1,000` gate, strict `clang -Werror`, `blood check --all-errors`, native tests, `ASan + UBSan + TSan`, `--release --opt z --lto full --strip-blame` build, zero-network symbol seal (`scripts/check_seal.sh` using `nm -Du` / `readelf --dyn-syms`), `--version`, conformance, and strict `scripts/check_verify_json.py` CLI smoke |
| `blood (macos-latest)` | macos | Same full Blood `0.0.25` gate suite on macOS (`aarch64-apple-darwin`) |
| `docs & hygiene` | ubuntu | `scripts/check_action_pins.sh`, `scripts/version_check.sh`, and `mkdocs build --strict` |

Required branch-protection checks on `master` are `blood (ubuntu-latest)` and
`blood (macos-latest)` (see [`BRANCH_PROTECTION.md`](../release/BRANCH_PROTECTION.md)).

The documentation is **also** deployed by
[`.github/workflows/docs.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/docs.yml)
to GitHub Pages on every push to `master`. Tag-triggered releases (`v*`) run via
[`.github/workflows/release.yml`](https://github.com/joe-broadhead/trace-vault/blob/master/.github/workflows/release.yml)
with `SHA256SUMS.txt` and `actions/attest-build-provenance`.

## Local equivalents

`make ci` runs the core gate set (`check`, `test`, `sanitize`, `seal`,
`conformance`, `smoke`), and `make smoke` runs the CLI end-to-end path against
`fixtures/providers`. See [AGENTS.md](agents.md) for the full command list.

## Reproducing the extended drills

```sh
make build
SOAK_CYCLES=20 TRACE_VAULT_BIN=./tv/trace-vault ./scripts/soak.sh
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/dogfood-qualify.sh /tmp/dogfood.json
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/rc-drills.sh /tmp/rc-drills.json
TRACE_VAULT_BIN=./tv/trace-vault ./scripts/encrypted-backup-drill.sh
```

## Toolchain

The Blood toolchain is pinned to **`0.0.25`** in `workspace.blood` and
`.github/workflows/ci.yml` (installer commit and SHA-256 verified in CI).
System build dependencies are `clang`, `libsqlite3` (+ FTS5), OpenSSL
`libcrypto`, and `libzstd`. Zero third-party Blood package dependencies are used
(no `deps` field in `tv/package.blood`). Historical Rust `1.0.0` CI and source are
preserved on branch `rust-archive` (tag `rust-archive-9431342`).
