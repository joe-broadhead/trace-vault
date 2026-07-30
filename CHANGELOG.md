# Changelog

All notable changes to this project are documented in this file.

## [0.1.0-alpha.3] — 2026-07-30

### Added
- Process-kill harness (`scripts/fault-kill-harness.sh`) and inject-fault env gates
- Atomic restore staging with verify-before-adopt
- Dual-build compare + fixture accounting scripts
- CI Actions pinned by full commit SHA; dual-build + kill harness jobs

## [0.1.0-alpha.2] — 2026-07-30

### Fixed (external audit remediation)
- Ingest cursor no longer advances past a failed batch (silent-loss path)
- StarTrace adapter rewritten for binary schema + domain-separated hash + per-session cursor
- Deletion redacts vault content and blocks FTS resurrection after rebuild
- Expanded `verify` (integrity_check, raw/blob checks, tombstone search leaks)
- Installation-scoped session IDs; tool call/result merge; auto-occurrences
- Version/docs demoted from false RC to **alpha**; release gates reopened

### Notes
- Repository remains **private**. Not public-release-ready.
- Dual license Apache-2.0 OR MIT.

## [0.1.0-rc.1] — 2026-07-30 (superseded / rejected)

Prior candidate rejected by audit; kept for history only.

