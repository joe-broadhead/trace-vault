# Glossary (v0.1)

| Term | Meaning |
|------|---------|
| **Provider / source adapter** | Code that discovers and normalizes one native tool’s storage |
| **Installation** | Local machine identity for path portability |
| **Source object** | One discoverable file/DB under a root (JSONL, SQLite, …) |
| **Snapshot** | Read-only consistent view of a live SQLite DB (online backup) |
| **Raw record** | Immutable observation of a native record with payload + hash |
| **Canonical event** | Normalized event with provenance to raw |
| **Occurrence** | Observation of content that may appear in multiple places |
| **Session / branch / fork** | Execution thread models; branches derived or native |
| **Copied ancestry** | Same content observed in multiple sessions (correlation, not merge) |
| **Replay / export** | Re-export of evidence; not native tool authority |
| **Correlation** | Link between events/sessions (e.g. same content, tool call→result) |
| **Turn** | Derived user/assistant pairing for product UX |
| **Model request / provider attempt** | Request vs transport attempt lifecycle where native data exposes it |
| **Tool execution** | Tool call/result pairing |
| **File effect** | Normalized file change / path effect from tools |
| **Repository identity** | Git remote/path identity when present |
| **Quarantine** | Raw retained but not trusted for canonical projection |
| **Exclusion / tombstone** | Soft-delete by provenance within the vault only |
| **Derivation** | Rebuildable projections (FTS, turns, correlations) |
| **Schema fingerprint** | Deterministic id of observed source schema |
| **Support state** | tested / compatible / partial / unknown / unsupported / corrupt |

See also `docs/architecture/LAYERS.md`.
