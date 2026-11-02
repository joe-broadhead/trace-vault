# Support policy

## Scope
- Local single-user CLI on **macOS** and **Linux** (primary).
- The providers, and how far each one is supported, are listed in
  `docs/providers/SUPPORT_MATRIX.md`. Each provider page lists its limits.

## Not supported
- Hosted multi-tenant deployments
- Windows first-class guarantees (experimental)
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
Provider support is fingerprint-based. Newer native schemas may report partial/unknown until fixtures are updated.
