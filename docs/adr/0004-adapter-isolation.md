# ADR 0004 — Adapter isolation

## Decision
Adapters implement `tv_adapters::sdk::Adapter`, emit raw envelopes + canonical emissions only, and never open vault SQL or mutate native stores.

## Consequences
- Core services own commit, identity, and derivation
- New providers are additive modules + fixtures + registry entries
