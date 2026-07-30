# VISION — trace-vault v0.1

**Status:** binding product contract for v0.1.0-rc.1  
**Owner:** Joseph Broadhead  
**Visibility:** repository remains **private** until Joseph manually publishes

## One-sentence promise

**trace-vault ingests supported agent traces read-only, preserves every source record with exact provenance, reconstructs execution and lineage faithfully, avoids double-counting copied history, and exposes one rebuildable local SQLite vault for search, audit, and export.**

## Why it exists

Agent work is fragmented across harnesses (Pi, OpenCode, Grok, Claude Code, Codex, Hermes, OpenClaw, StarTrace). Operators need a **local, lossless warehouse** of what agents actually did—without replacing native tools as sources of truth.

## Non-negotiable invariants

1. **Native stores remain authoritative** — collection is read-only; never mutate provider files/DBs.
2. **Zero silent drops** — every observed source record is accounted (stored, quarantined, excluded, or failed with reason).
3. **Lossless raw provenance** — raw evidence + coordinates + content hashes are immutable.
4. **Deterministic rebuild** — derived projections (turns, FTS, correlations) can be rebuilt from raw/canonical.
5. **Copied history is not double-counted as unique executions** — correlations/occurrences distinguish observations.
6. **Privacy by default** — private FS modes; redacted search; no telemetry; support bundles exclude raw payloads.
7. **Publication is human-only** — no automation may change GitHub visibility or publish packages publicly without Joseph.

## v0.1 product boundary

| In scope | Out of scope |
|----------|--------------|
| Local CLI + library | Hosted multi-tenant SaaS |
| Eight named providers (fixture-backed) | Arbitrary remote APIs as primary store |
| SQLite vault + content-addressed blobs | Replacing native session replay UIs |
| Search / lineage / export / backup | Agent harness / supervisor / RAG memory |
| Optional blob encryption | Perfect secret scanning |
| macOS + Linux primary | Windows first-class (secondary/experimental) |

## Supported providers (v0.1)

Pi, Claude Code, Codex, Grok, OpenCode, Hermes, OpenClaw, StarTrace — see `docs/providers/SUPPORT_MATRIX.md`.

## Release rule

Closing “public-release-ready” means the **private** candidate is evidence-backed.  
**Only Joseph** may set the repository public and authorize the first public package/release.

## Glossary

Canonical terms: [`docs/GLOSSARY.md`](GLOSSARY.md).
