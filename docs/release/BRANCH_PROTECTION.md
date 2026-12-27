# Branch Protection

`master` in `joe-broadhead/trace-vault` enforces:

- Required status checks: `blood (ubuntu-latest)`, `blood (macos-latest)` (`strict: true`)
- `enforce_admins: true`
- `allow_force_pushes: false`
- `allow_deletions: false`

All changes land via pull request. The historical Rust `1.0.0` line stays preserved on branch `rust-archive` (tag `rust-archive-9431342`).
