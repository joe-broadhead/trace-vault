---
hide:
  - navigation
  - toc
---

# trace-vault

<p class="subtitle">
Private, read-only evidence vault for coding-agent traces — rebuilt in <strong>Blood 0.0.25</strong> over an audited thin C shim (&lt; 1,000 LOC).
</p>

Point `trace-vault` at your agent home directories to get a private, content-addressed SQLite vault with exact provenance, linear-time secret redaction, optional `TV02` AES-256-GCM encryption, FTS5 search, 10-invariant verification, and cross-harness Context Packs.

<div class="grid cards" markdown>

-   :material-clock-fast:{ .lg .middle } __30-Second Quickstart__

    ---

    Build in Blood `0.0.25`, initialize an owner-only vault, ingest local sessions, and verify every invariant.

    [:octicons-arrow-right-24: Quickstart](user/QUICKSTART.md)

-   :material-shield-lock:{ .lg .middle } __Zero Network · TV02 Encryption__

    ---

    No `.Net` capability and zero network symbols (CI-sealed). Optional `TV02` HKDF-SHA256 + AES-256-GCM encrypts payloads and leaves FTS empty by default (operational metadata remains plaintext in SQLite).

    [:octicons-arrow-right-24: Security](security/SECURITY.md)

-   :material-database-search:{ .lg .middle } __13 Agent Providers__

    ---

    Read-only adapters for Pi, Claude Code, Codex, OpenCode (v1+v2), Grok, Hermes, OpenClaw, Goose, Prime, Pi Durable, and dsh.

    [:octicons-arrow-right-24: Support Matrix](providers/SUPPORT_MATRIX.md)

-   :material-swap-horizontal:{ .lg .middle } __Context Packs (`v1`)__

    ---

    Emit integrity-hashed, redacted `context-pack.v1` handoffs for continuing work across harnesses with `harness-relay`.

    [:octicons-arrow-right-24: Context Packs](user/CONTEXT_PACK.md)

-   :material-check-decagram:{ .lg .middle } __10-Invariant Verify__

    ---

    SQLite integrity, FK checks, inline/event/blob SHA-256, encryption boundary, FTS5 parity, tombstone leaks, handoff cycles, and JSONL continuity.

    [:octicons-arrow-right-24: Testing](architecture/TESTING.md)

-   :material-backup-restore:{ .lg .middle } __Manifest Backup & Restore__

    ---

    Consistent online SQLite snapshot + relative `blobs/` + SHA-256 manifest, verified before atomic adopt on restore.

    [:octicons-arrow-right-24: Disaster Recovery](runbooks/DISASTER_RECOVERY.md)

</div>

!!! warning "Not a sole archive"
    `trace-vault` is **read-only toward native agent stores** and makes **no network, telemetry, or cloud calls**. Keep native provider stores as your primary archive. See [Vision](VISION.md) and [Claim Matrix](architecture/CLAIM_MATRIX.md).

## 30-second path

```bash
# Prerequisites: Blood 0.0.25, clang, libsqlite3, OpenSSL libcrypto, libzstd
git clone https://github.com/joe-broadhead/trace-vault.git && cd trace-vault
make ci                       # C LOC gate + -Werror + check + native/ASan/UBSan + build + seal + conformance + smoke

export TRACE_VAULT_DIR=~/.trace-vault
./tv/trace-vault init
./tv/trace-vault ingest --root ~/.claude --root ~/.codex --root ~/.pi
./tv/trace-vault status
./tv/trace-vault search "migration"
./tv/trace-vault verify
```

Historical Rust `1.0.0` source is preserved on branch `rust-archive` (tag `rust-archive-9431342`).
