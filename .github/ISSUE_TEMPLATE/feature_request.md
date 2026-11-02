---
name: Feature request
about: Suggest a capability or a change in behavior
labels: enhancement
---

## What you want to do

The task or workflow, not the implementation.

## Why the current behavior doesn't cover it

## What you have in mind

Optional. If it touches the CLI, a provenance coordinate, or the Context Pack
contract, sketch the shape.

## Scope check

`docs/concepts/vision.md` defines the product; `docs/concepts/claim-matrix.md`
records what is actually claimed. trace-vault is the read-only evidence plane —
it is deliberately **not** an agent harness, a model runtime, a RAG/vector
store, a native replay UI, or a hosted service, and it never mutates a native
store. If your request depends on one of those, say so, so it can be weighed
against the non-goals rather than assumed unplanned.
