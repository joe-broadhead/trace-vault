# Branch protection and hermetic CI (private repo)

## Implemented in-repo

| Control | Location |
|---------|----------|
| Least-privilege CI | `.github/workflows/ci.yml` `permissions: contents: read` |
| RC workflow | `release-candidate.yml` contents:read + actions:write only |
| Locked builds | `--locked` everywhere |
| Toolchain pin | `rust-toolchain.toml` |
| **Actions pinned by SHA** | checkout, rust-toolchain, rust-cache, cargo-deny, upload-artifact |
| Dual build evidence | `scripts/dual-build-compare.sh` + CI job `dual-build` |
| Process-kill harness | `scripts/fault-kill-harness.sh` |
| Fixture accounting | `scripts/fixture-accounting.sh` |
| CODEOWNERS | `.github/CODEOWNERS` |
| License/bans | `cargo deny` job |
| No visibility APIs | workflows never call repo admin settings |

## Joseph: enable on GitHub (one-time)

Settings → Branches → Branch protection rule for `main`:

1. Require status checks: CI `test`, `macos` (when available)
2. Require conversation resolution (optional during solo private RC)
3. Restrict who can push (optional; private RC may allow owner direct push)
4. Do **not** grant workflows `administration` permission

## Contributor policy

See `CONTRIBUTING.md`. Direct push to `main` is allowed for private RC velocity by the owner only; automation must still be green before RC tags.
