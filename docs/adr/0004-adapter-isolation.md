# ADR 0004: Adapter isolation

## Status
Accepted.

## Decision
Adapters implement `tv_adapters::sdk::Adapter`, emit raw envelopes and canonical emissions only, and never open the vault database or write to a native store.

## Consequences
- The store owns commits, identity and derivation.
- A new provider is an additive module, a fixture, discovery rules and a registry entry ([Adapter authoring](../contributing/adapter-authoring.md)).
