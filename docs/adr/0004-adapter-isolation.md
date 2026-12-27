# ADR 0004 — Adapter isolation

## Decision
Adapters live in `tv/adapters.blood`, emit raw envelopes + canonical emissions only, and never open the vault DB for writes or mutate native stores.

## Consequences
- Core services own commit, identity, and derivation
- New providers are additive modules + fixtures + registry entries
