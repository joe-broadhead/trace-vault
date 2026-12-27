# Release Status (`trace-vault` Blood `0.0.25`)

- **Current line:** Blood `0.0.25` port over a strictly `< 1,000`-line thin C shim (`tv/c/`), no `deps` field in `tv/package.blood` (zero third-party Blood package dependencies), zero `.Net` capability and zero network symbols (enforced by `make seal`).
- **Historical Rust baseline:** Preserved on branch `rust-archive` (tag `rust-archive-9431342`).
- **CI gates:** `blood (ubuntu-latest)`, `blood (macos-latest)`, `docs & hygiene`, and `build` (MkDocs Pages), including strict C `-Werror`, `< 1,000` C LOC check, `blood check --all-errors`, native tests, `ASan + UBSan`, release `--strip-blame` build, binary seal, adapter conformance, and smoke checks.
- **Branch protection:** `master` enforces `strict: true`, `enforce_admins: true`, and required checks `["blood (ubuntu-latest)", "blood (macos-latest)"]`.
