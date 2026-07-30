# Support policy (v0.1 RC)

## Scope
- Local single-user CLI on macOS and Linux (primary).
- Eight built-in providers listed in the README.

## Not supported
- Hosted multi-tenant deployments
- Windows first-class guarantees (best-effort)
- Recovery of native provider stores after user deletion
- Guarantees that redaction finds every secret

## How to get help
1. Run `trace-vault doctor` and `trace-vault support-bundle --out /tmp/tv-support`.
2. Open a private report with the **redacted** support bundle only.
3. Security issues: see `docs/security/SECURITY.md`.

## Compatibility
Provider support is fingerprint-based. Newer native schemas may report partial/unknown until fixtures are updated.
