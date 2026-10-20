# Support policy (v1.0.0)

## Scope
- Local single-user CLI on **macOS** and **Linux** (primary).
- **GA** providers per `docs/providers/SUPPORT_MATRIX.md` (Pi, Claude Code, Grok, OpenCode). That class is the v1.0.0 dogfood freeze and was not re-qualified on 2026-10-20.
- **Supported** providers (Codex, Hermes, OpenClaw, Goose, Prime, Pi Durable, dsh) have a production contract: fixture conformance, a named schema check, and the limits on their provider page. Supported is not GA. OpenClaw had no session store to check on 2026-10-20.

## Not supported
- Hosted multi-tenant deployments
- Windows first-class guarantees (experimental)
- Sole-archive use / recovery after deleting native provider stores
- Invoice-grade usage/cost accounting
- Guarantees that redaction finds every secret

## How to get help
1. Run `trace-vault doctor` and `trace-vault support-bundle --out /tmp/tv-support`.
2. Open a report with the **redacted** support bundle only (no raw payloads).
3. Security issues: see `docs/security/SECURITY.md` and root `SECURITY.md`.

## Compatibility
Provider support is fingerprint-based. Newer native schemas may report partial/unknown until fixtures are updated.
