---
name: Bug report
about: Something behaves differently from how it is documented
labels: bug
---

**Security problem? Do not file it here** — report it privately as described
in `SECURITY.md`.

**Never paste real session data, a vault database, secrets, or raw trace
payloads.** A `trace-vault verify`/`status`/`doctor` summary is safe to share;
`support-bundle` output is designed to exclude raw payloads (still skim it).
Attach a *synthetic* fixture if you can.

## What happened

## What you expected

## Reproduction

The smallest sequence that shows it, and which provider(s) are involved
(`pi`, `claude-code`, `codex`, `grok`, `opencode`, `hermes`, `openclaw`,
`goose`, `prime`, `pi-durable`, `dsh`).

## Environment

- trace-vault version (`trace-vault --version`):
- OS and architecture:
- Provider and its CLI version:
- Built from source, or a packaged release artifact?
- Vault size (`trace-vault status`: sources / raw / events):

## `doctor` / `status`

```
paste `trace-vault doctor` and `trace-vault status` here (no vault contents)
```

## `verify` summary

```
paste the summary lines from `trace-vault verify` (exit code matters: 0 ok, 2 warnings, 3 hard failure)
```
