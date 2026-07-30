# Changelog

All notable changes to this project are documented in this file.

## [0.1.0-rc.1] — 2026-07-30

### Added
- M1: lossless core — SQLite store, raw evidence, cursors, adapter SDK, reference adapters
- M2: eight provider adapters (Pi, Claude Code, Codex, Grok, OpenCode, Hermes, OpenClaw, StarTrace)
- M3: turns, branches, correlations, FTS5 search, export/backup/restore, full operator CLI
- M4: AES-GCM optional encryption, tombstones, support bundles, fault/scale tests, threat model
- M5: release-candidate packaging, SBOM/checksum scripts, governance docs, RC gate evidence

### Security
- Private filesystem defaults (0700/0600)
- Redacted search and support bundles
- Provenance-scoped deletion with tombstones

### Notes
- Repository remains **private** until explicit human publication.
- Dual license Apache-2.0 OR MIT.
