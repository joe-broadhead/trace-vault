# Limitations

What trace-vault does not claim. Each item here is a deliberate boundary or a
known gap; the [claim matrix](claim-matrix.md) lists what it does claim and
the tests behind each claim.

## Not a sole archive

Keep your agents' own session files. trace-vault is a verifiable, searchable
copy of what it read, not a replacement for the native stores:

- Provider support varies, and a new version of an agent can change its
  format before an adapter is updated. Records an adapter cannot read are
  quarantined, not lost, but they are not reconstructed either.
- `verify` checks what it implements (below); it is not proof that nothing
  was ever missed.
- The vault has been exercised on fixtures, crash and restore drills and
  day-to-day use, not on a long, measured live soak.

Deleting the native stores and relying on the vault alone is unsupported.

## What `verify` means

`verify` passing means the implemented checks passed: database integrity,
hashes, cursor and batch continuity, JSONL byte ranges, SQLite high-water
marks, references, the search index, lineage and sealed rows. It is not a
certificate that no record was ever missed. On a large vault it runs SQLite's
`quick_check` and caps some scans at 250,000 rows unless you pass `--full`.

Incompleteness (exit 2) is normal on live data: interrupted agents leave tool
calls without results.

## Integrity is not tamper evidence

Content hashes and Context Pack `integrity` are unkeyed SHA-256. They detect
corruption and accidental edits. Anyone who can write the vault can rewrite a
record and its hash.

## Encryption is partial

Only records larger than 64 KiB are encrypted, and only when you turn it on.
Small records, metadata, derived data and opted-in search text stay plaintext,
and nothing protects the vault from software running as your user. See
[Encryption](../guides/encryption.md).

## Redaction is best-effort

Redaction recognises credential formats and secret-looking keys. A secret with
no recognisable shape can reach the search index, an export or a Context Pack.

## Provider depth varies

Some adapters model sessions shallowly (Codex), read only some tables (Hermes,
Goose), or have been checked only against fixtures (OpenClaw). Each provider
page lists its limits, and the [support matrix](../providers/SUPPORT_MATRIX.md)
says how each class was checked.

## Usage and cost are approximate

Token counts are what each agent recorded. `estimated_cost` uses built-in
price snapshots, and Grok's native cost scale is inferred. Do not use `usage`
for billing.

## Platforms

macOS and Linux are supported. Windows is experimental: its CI job is allowed
to fail, file permissions are not restricted, and `enroll` installs no
scheduled job.

## Single user, single machine

One vault belongs to one user on one machine. There is no sync between
machines, no server, and no multi-user access control.
