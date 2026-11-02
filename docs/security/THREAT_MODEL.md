# Threat model

What trace-vault protects, from whom, and what it deliberately does not.
Reporting a vulnerability: [Security policy](SECURITY.md).

## Assets

- **Native agent traces**: prompts, model output, tool output, file paths,
  source code and often credentials, in the agents' own stores.
- **The vault**: `vault.sqlite3`, `blobs/`, the search index, temporary
  snapshots, `enrollment.json` and the supervisor logs.
- **The encryption key**, when encryption is on.
- **What you write out**: backups, exports, Context Packs, support bundles.
- **Release artifacts**: archives, checksums and signatures.

## Trust boundaries

1. **Native stores are untrusted input** and are only ever read. JSONL is
   opened read-only; SQLite is copied with the online backup API and the copy
   is read. Trace content can be written by anyone who can influence an agent:
   a web page, a repository's `AGENTS.md`, tool output.
2. **The local user is trusted**: the vault, its key, and the commands run on
   it are theirs. trace-vault does not defend the vault against the user's own
   account.
3. **Adapters parse hostile JSON and SQLite** and must not write a source, open
   paths outside it, or crash on bad input.
4. **Outputs cross a boundary** when the operator sends them somewhere: a
   Context Pack to another vendor's model, a support bundle to an issue.
5. **Supply chain**: crates.io dependencies, GitHub Actions, and the release
   workflow.

## Threats and controls

| Threat | Control | Status |
|---|---|---|
| Malicious trace content: prompt injection carried into a Context Pack | Every turn has a `trust` label; harness-inserted user-role text is `harness_injected`, tool output `untrusted_tool_output`. The contract requires consumers to render turns as fenced, quoted history inside a per-pack random delimiter, never as instructions, and never to raise a label ([contract](../contracts/context-pack.md#trust-levels-and-rendering)). | Mitigated for consumers that follow the contract. trace-vault cannot enforce rendering. |
| A forged handoff marker in tool output, file contents or a later message, to join a session, fake lineage, or trigger deletion cascades | A marker counts only as the whole first line of a session's first user-authored message. Anywhere else it is ordinary text. | Mitigated. A user who pastes a marker as their first message still creates a link. |
| Secrets in traces reaching the search index, packs, exports or bundles | Pattern-based redaction of known credential formats, applied inside JSON values too, failing closed if the rules cannot load. `--redaction strict` adds high-entropy tokens. Exports leave raw payloads out by default; support bundles never include them. | Partial: a secret with no recognisable shape can pass. Treat the index and outputs as sensitive. |
| Hostile paths and oversized input | Discovery refuses the home directory, its ancestors and mount points as walk roots, and stays below depth 16; blob paths are confined to `blobs/`; a JSONL line over the adapter's `max_record_bytes` (16 MiB, 32 MiB for Codex) is hashed without buffering and quarantined. | Mitigated. |
| Reading more than the operator meant | `enroll` and `context-pack --refresh` walk each provider's session directory, not its whole home; unrecognised files are skipped unless `--include-unrecognized`; harness-relay bot profiles are read only with `enroll --include-bots` or a refresh of a bot-hosted provider. | Mitigated. An explicit `--root` is walked as given. |
| Another local user reading the vault | Vault directory `0700`; database, blobs, keys, logs and outputs `0600`. | Mitigated on Unix. Windows gets no special permissions. |
| **Malware or another process running as the same user** reading the vault | None. It can read the database, the blobs, and the key: from a key file, from `keys/master.key`, or from the keychain with `/usr/bin/security`, without a prompt. | **Not mitigated.** Out of scope. |
| Copied vault or backup media (a stolen disk image, a sync folder, a backup drive) | Optional AES-256-GCM encryption of oversized records with the key **outside** the vault: an encrypted record leaves no plaintext copy in `vault.sqlite3` ([ADR 0012](../adr/0012-encryption-at-rest.md)). | Partial: records at or below 64 KiB, metadata, derived data and opted-in search text stay plaintext. An in-vault key protects only copies that leave without `keys/`. |
| A mismatched or substituted key splitting a vault | The key fingerprint is pinned in the vault; every source, including `TRACE_VAULT_KEY_FILE`, is checked against it and fails closed. | Mitigated. |
| Undetected corruption: a damaged blob, truncated database, rewritten JSONL | Unkeyed SHA-256 content hashes, cursor and batch continuity, byte-range and high-water checks in `verify`; atomic blob writes; restore verifies before adopting. | Detects corruption. **Not tamper evidence:** anyone who can write the vault can recompute the hashes. |
| A writer holding `vault.lock` to block readers (for example a long `sync` while a pack is needed) | Read commands take no lock and read the last committed state. A second writer waits up to `--lock-timeout` (5 s) and exits 75; `context-pack --refresh` falls back to building from existing data. | Mitigated. A writer can still delay other writers. |
| Two writers at once | One exclusive OS file lock, released by the kernel when the holder dies. The documentation never advises deleting `vault.lock`. | Mitigated. |
| The scheduled job as a persistence foothold | `enroll --commit` installs only a per-user launchd agent or systemd user timer that runs `trace-vault --vault <dir> sync --enrolled`, from the binary path at install time; `unenroll` removes it. | Accepted. Anyone who can replace that binary already runs as the user. |
| Operator error destroying evidence | `--dry-run` on `delete`, `gc` and `retention`; tombstones instead of silent removal; `restore` keeps the tree it replaces and never deletes a key; backups warn when the key is not included. | Mitigated. |
| Native store modified by trace-vault | No adapter writes; SQLite is read from a snapshot. | Mitigated by design and tests. |
| A compromised dependency or Action | `Cargo.lock` with `--locked` builds; `cargo deny` (licences, advisories, sources); Actions pinned to commit SHAs; least-privilege workflow tokens. | Partial: no fuzzing or dependency review beyond advisories. |
| A tampered release artifact | Release archives are built in CI; `SHA256SUMS` is signed with keyless Sigstore cosign tied to the release workflow and tag ([verifying](../getting-started/install.md#verifying-a-download)). Locally built archives are unsigned. | Mitigated for releases built by `release.yml`. |

## Residual risks

- **Same-user access is out of scope.** Encryption protects copies of the
  vault, not a running system.
- **Encryption covers oversized records only.** Small records, canonical
  metadata (ids, times, working directories, tool names, content hashes),
  derived projections, opted-in search text, temporary snapshots, and anything
  written out stay plaintext. A content hash can confirm a guessed record.
- **Losing the key loses the encrypted records**: their raw bytes, event
  payloads and tool output. There is no recovery key.
- **Redaction is best-effort.** It recognises formats; it does not understand
  meaning.
- **Integrity is corruption detection**, for vault content and for Context
  Pack `integrity` alike.
- **Native stores are outside deletion's reach.** Deleting from the vault does
  not delete the agent's copy, nor backups, exports or packs already written.
- **`verify` is not a proof of completeness.** It checks what it implements;
  see [Limitations](../concepts/limitations.md).
- Fuzzing and mutation testing are not part of the release gate. The test suite
  covers property, fault-injection, crash-recovery, restore and redaction
  corpus tests.

## Where the controls are tested

[Claim matrix](../concepts/claim-matrix.md) maps each control to the tests that
check it.
