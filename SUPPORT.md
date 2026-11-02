# Support policy

## Scope
- Local single-user CLI on **macOS** and **Linux** (primary).
- The providers, and how far each one is supported, are listed in
  `docs/providers/SUPPORT_MATRIX.md`. Each provider page lists its limits.
- What trace-vault does not claim: `docs/concepts/limitations.md`.
- Troubleshooting: `docs/guides/troubleshooting.md`.

## Not supported
- Hosted multi-tenant deployments
- Windows first-class guarantees (experimental: no scheduled job from
  `enroll`, no restricted file permissions)
- Sole-archive use / recovery after deleting native provider stores
- Invoice-grade usage/cost accounting
- Guarantees that redaction finds every secret

## How to get help
1. Run `trace-vault doctor` and `trace-vault support-bundle --out <dir>`.
2. Open an issue with the doctor output and, if useful, the support bundle. The
   bundle is designed to exclude raw payloads, but read it before you attach it.
   Never attach a vault or real session data.
3. Security issues: report them privately as described in `SECURITY.md`, not in
   an issue.

## Compatibility
Each adapter records the schema fingerprint of every source it reads. A newer
version of an agent can change its format; records the adapter cannot read are
quarantined and counted by `verify`, not dropped, until the adapter is
updated.
