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
| Encrypted backup drill | `scripts/encrypted-backup-drill.sh` |
| RC drills | `scripts/rc-drills.sh` |
| CODEOWNERS | `.github/CODEOWNERS` |
| License/bans/advisories | `cargo deny` job |
| No visibility APIs | workflows never call repo admin settings |
| MSRV gate | CI job `msrv` (1.85) |

## Applied on GitHub (2026-08-02) — audit item 22

Branch protection on `master` (API-confirmed):

| Setting | Value |
|---------|--------|
| Required status checks (strict) | `test`, `msrv`, `dual-build`, `macos` |
| Required linear history | **on** |
| Allow force pushes | **off** |
| Allow deletions | **off** |
| Enforce admins | **off** (owner may direct-push for private alpha velocity) |
| Required approving reviews | **0** (PR path optional; stale review dismiss on) |

Repository remains **private**. Protection does not change visibility.

## Contributor policy

See `CONTRIBUTING.md`. Owner direct push to `master` remains possible (`enforce_admins: false`) for private alpha velocity; non-admin pushes must satisfy protection. Automation must still be green before RC tags.
