# Security policy

trace-vault keeps a local copy of coding agents' session history. That history
can hold source code, credentials and personal data, so please report security
problems privately.

## Reporting a vulnerability

**Do not open a public issue, discussion or pull request for a vulnerability.**
Never attach a vault, raw traces, real session data or secrets to any report;
reproduce with synthetic data instead.

Report privately through either channel:

1. **GitHub private vulnerability reporting (preferred):**
   [report a vulnerability](https://github.com/joe-broadhead/trace-vault/security/advisories/new),
   or use **Report a vulnerability** on the repository's **Security** tab.
2. **Email:** **[MAINTAINER-CONTACT: private security email address]**.

Please include:

- the trace-vault version (`trace-vault --version`) and your platform;
- what an attacker can do, and what they need first (for example local access
  as the same user, or a crafted session file);
- the smallest reproduction you have, using synthetic data.

## What happens next

The maintainers will acknowledge the report, confirm or rule out the issue,
and keep you informed while a fix is prepared. Fixes ship in a new release with
a GitHub security advisory. We will agree the disclosure date with you, and we
credit reporters in the advisory unless you prefer not to be named.

## Supported versions

trace-vault is in pre-release. Fixes land on `master` and ship in the next
release. Only the latest release, including a pre-release, receives
security fixes.

| Version | Supported |
|---------|-----------|
| Latest release or pre-release | Yes |
| Anything older | No |

## Scope

In scope, for example:

- writing to, or changing, a provider's native session store (collection must
  be read-only);
- reading files outside the roots trace-vault was told to scan;
- secrets or session text leaking through search, export, Context Packs or
  support bundles beyond what the documentation describes;
- vault, key or backup files created with permissions wider than documented;
- weaknesses in encryption at rest or key handling;
- tampering with release artifacts or the release workflow.

What trace-vault does and does not protect against, including known
limitations, is in the
[threat model](https://github.com/joe-broadhead/trace-vault/blob/master/docs/security/THREAT_MODEL.md).
A behaviour that the threat model already lists as out of scope is not a
vulnerability, but a report that it is worse than documented is welcome.

## Encryption keys

Encryption at rest is optional (`trace-vault encrypt-key`). With it on, an
oversized record leaves no plaintext copy in the database.
[ADR 0012](https://github.com/joe-broadhead/trace-vault/blob/master/docs/adr/0012-encryption-at-rest.md)
states exactly what is encrypted and what stays plaintext.

- The key lives in a file outside the vault (`encrypt-key --key-file`), in the
  macOS keychain (`encrypt-key --keychain`), or in `$VAULT/keys/master.key`
  (the default, mode 0600). An in-vault key protects only copies of the vault
  that leave without `keys/`.
- The key's fingerprint is pinned in the vault; a different key fails closed.
- `TRACE_VAULT_KEY_FILE` overrides the key for one run. It is checked against
  the pinned fingerprint, and `encrypt-key --status` reports it.
- `backup` copies the key only with `--include-key`, so back the key up
  separately.
- Never commit a key, and never store one inside `blobs/`.
- Content hashes and Context Pack integrity are unkeyed SHA-256: they detect
  corruption, not tampering.

## Verifying releases

Release archives are signed in CI with Sigstore cosign. See
[verifying a download](https://github.com/joe-broadhead/trace-vault/blob/master/docs/getting-started/install.md#verifying-a-download).
