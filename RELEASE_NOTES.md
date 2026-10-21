<!--
  Go-public release body for v1.0.0 (procedure: docs/development/release.md,
  docs/release/RC_GATE.md). No release has been *published* yet: the repository
  stays private until the S3 GO, and only Joseph may change visibility or
  authorize a public release. Edit this file, not the release page, when
  preparing a release.
-->

## trace-vault 1.0.0 — private evidence vault for agent work

Point `trace-vault` at your agent home directories and get a private, **read-only**
SQLite vault over the records they hold: exact provenance, rebuildable search and
lineage, and trustworthy export / backup / deletion.

**Not a system of record and not a sole archive.** Provider depth varies (see the
support matrix), verification is strong but is not a complete zero-drop
certificate on multi-GB vaults, and there is no daemon, network, or telemetry.

### Highlights

- **Read-only collection.** Native stores are opened for reading and snapshotted,
  never written to; no daemon runs in the background.
- **Zero silent drops.** Every observed record lands in an explicit state
  (complete / partial / unknown / excluded / quarantined / failed).
- **Exact provenance, deterministic identities.** Derived layers rebuild
  byte-stable from raw and canonical tables.
- **Providers.** Pi, Claude Code, Grok, and OpenCode are **GA**. Codex, Hermes,
  OpenClaw, Goose, Prime, Pi Durable, and dsh are **Supported**.
- **Cross-harness Context Packs** let a live gateway continue one logical session
  in a different harness without re-explaining it.

### Documentation

- Site: <https://joe-broadhead.github.io/trace-vault/>
- Quickstart: [`docs/user/QUICKSTART.md`](docs/user/QUICKSTART.md)
- Support matrix: [`docs/providers/SUPPORT_MATRIX.md`](docs/providers/SUPPORT_MATRIX.md)
- Data model: [`docs/architecture/DATA_MODEL.md`](docs/architecture/DATA_MODEL.md)
- Security / threat model: [`docs/security/THREAT_MODEL.md`](docs/security/THREAT_MODEL.md)

### License

Dual-licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT).
