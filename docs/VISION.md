# VISION.md — trace-vault

**Binding product vision** · Owner: repository maintainer  
**Canonical issue:** [joe-broadhead/trace-vault#1](https://github.com/joe-broadhead/trace-vault/issues/1)  
**Visibility:** repository remains **private** until the repository maintainer manually publishes  
**Glossary:** [`docs/GLOSSARY.md`](GLOSSARY.md) · **Claims:** [`docs/architecture/CLAIM_MATRIX.md`](architecture/CLAIM_MATRIX.md)

This file is kept in lockstep with issue #1. Prefer editing both together; the issue is the durable discussion surface, this file is the in-repo contract for agents and contributors.

---


> **The local evidence plane for agent work.**

`trace-vault` gives operators one private, lossless, provenance-exact place to keep what agents actually did—across every harness—without becoming the source of truth for any native tool and without shipping traces to the cloud.

Agents **do** the work.  
Native tools **own** their live sessions.  
`trace-vault` **preserves, accounts, and reconstructs** the evidence.

---

## Status of this document

This document defines the durable product vision and decision boundaries for `trace-vault`.

It is intentionally more stable than the implementation roadmap, Linear epics, or the current beta release status. It describes what the project is trying to become, what value it must uniquely provide, and which attractive adjacent problems it must decline.

Architecture, adapters, milestones, and individual operations may evolve. The principles and product boundary in this document should change only through an explicit project-level decision.

Repository visibility, public packaging, and sole-archive claims are **policy gates**, not automatic consequences of green CI.

---

## 1. The problem

Agent work is real work. It produces decisions, tool calls, file effects, model usage, failures, retries, and multi-step lineage.

That work is currently trapped in **fragmented native stores**:

- Claude Code JSONL under project trees  
- Codex rollout logs  
- Pi session files  
- Grok / OpenCode / Hermes / OpenClaw databases and journals  
- ad hoc copies, exports, and “share this chat” dumps  

Each store is optimized for **its own product**, not for cross-tool accountability:

- formats drift without notice  
- paths are machine-local and brittle  
- copies of the same conversation appear as unrelated sessions  
- incomplete tool pairs and mid-flight crashes are normal  
- search, privacy, retention, and audit are inconsistent or absent  
- deleting or redacting “what left the machine” is rarely first-class  

The weakness is not that agents exist. The weakness is that **there is no trustworthy local warehouse of agent evidence**.

Operators need answers like:

- What did agents actually do on this machine last week?  
- Which session introduced this file change?  
- Did we already ingest this history, or is it a copy?  
- Can I delete one sensitive session from the vault without resurrecting it on the next scan?  
- Can I restore a backup and prove the vault is still coherent?  

At one extreme, people grepping log directories and pasting into docs. At the other, hosted “agent memory” products that own the data, the model, the UI, and the retention policy.

The missing primitive is a narrow one:

> **A private, read-only collector that seals agent traces with exact provenance, reconstructs execution lineage, and never silently loses or double-counts evidence.**

That is the problem `trace-vault` exists to solve.

---

## 2. Our vision

Any serious operator of AI agents should be able to keep a **private, rebuildable evidence vault** of every supported agent session on their machines—without surrendering ownership to a SaaS, without mutating native tools, and without trusting an opaque “memory” product.

`trace-vault` should become the standard **evidence plane** beneath agent operations:

- a world-class local CLI and library  
- exact raw sealing (bytes, hashes, coordinates, native projections)  
- deterministic canonical graph (sessions, events, tools, occurrences)  
- rebuildable derived projections (turns, branches, correlations, search)  
- privacy defaults that match proprietary and personal work  
- verify, backup, restore, and provenance-scoped deletion as product surfaces—not afterthoughts  

Native stores remain usable without `trace-vault`.

That is not a fallback. It is the design: the vault is a **mirror of evidence**, not a replacement for the tools that generated it.

---

## 3. The one-sentence product promise

> Point `trace-vault` at your agent home directories and get a private SQLite vault that ingests supported traces read-only, preserves every observed record with exact provenance, reconstructs lineage without double-counting copies, and exposes search, audit, export, backup, and deletion you can actually trust.

---

## 4. What `trace-vault` is

`trace-vault` is a Rust-native **evidence control plane** for agent work traces.

It combines five responsibilities that must work as one coherent system:

1. **Discovery & safe capture**  
   Find provider stores under authorized roots; open SQLite via snapshots; stream JSONL with byte cursors; never write back to native files.

2. **Lossless raw sealing**  
   Every observation becomes an immutable raw record (or an explicit quarantine / exclusion / failure with reason), with content hashes, coordinates, and optional content-addressed blobs.

3. **Canonical reconstruction**  
   Normalize heterogeneous providers into sessions, events, tool executions, and occurrences—preserving native identity where it exists, inventing none without accounting.

4. **Rebuildable derivation**  
   Turns, branches, correlations, file effects, usage summaries, and FTS are projections. They can be wiped and rebuilt from sealed evidence.

5. **Operator trust surfaces**  
   `verify`, backup/restore, export, retention, provenance deletion/tombstones, encryption options, and support bundles that do not leak raw payloads by default.

`trace-vault` is infrastructure for evidence, not an agent product UI.

---

## 5. What `trace-vault` is not

`trace-vault` is **not** the agent’s brain.

It does not decide what to do next, which model to call, what is true, or what should be remembered for reasoning. Deterministic tooling can guarantee **mechanical accounting**; it cannot guarantee **semantic truth**.

`trace-vault` is also not:

- a hosted multi-tenant SaaS or cloud sync product  
- an agent harness, supervisor, or orchestrator  
- a model runtime or provider abstraction  
- a vector database, RAG framework, or “second brain”  
- a replacement for native session replay UIs  
- a general-purpose log shipper or SIEM  
- a perfect secret scanner or DLP suite  
- a real-time collaborative multi-user server  
- a marketplace of plugins that mutate product semantics  
- an invoice-grade billing system for model usage  
- the source of truth for any provider’s live session state  

Those systems may **use** `trace-vault` (or compose beside it). They are not part of `trace-vault`.

---

## 6. The value we add

### 6.1 One vault, many harnesses

Operators run multiple agents. The vault’s value is **cross-tool continuity**: the same machine, installation identity, search, lineage, and retention policy across providers—without forcing a single vendor.

### 6.2 Native authority without vault naivety

Native stores remain authoritative for live work. The vault never “corrects” them in place.

But the vault is not naive: it seals what it saw, when it saw it, with coordinates and hashes, so later mutation of a live SQLite or rewrite of a JSONL mid-file is **detectable** rather than silently absorbed.

### 6.3 Zero silent drops

An observed record must end in an explicit fate:

- stored and normalized  
- stored and quarantined  
- excluded / tombstoned  
- failed with reason  

“We didn’t feel like keeping it” is not a valid outcome.

### 6.4 Copies are not unique executions

The same content may appear in multiple sessions (export, fork, re-run, paste).  
`trace-vault` distinguishes **observations** (occurrences) from **unique content**, so metrics and lineage do not invent phantom work.

### 6.5 Derived layers stay disposable

Search indexes, turns, and correlations are conveniences.  
If they rot, rebuild them.  
If they disagree with raw, raw wins.

### 6.6 Privacy is a product feature

Default filesystem modes are private. There is no telemetry, no network listener, no phone-home.  
Search is redacted by design. Support bundles exclude raw payloads. Deletion is provenance-scoped and anti-resurrection-aware.

### 6.7 Trust is operational, not rhetorical

`verify`, backup, restore, crash-safe cursors, and soak/dogfood gates exist because evidence systems fail in boring ways: partial commits, lock races, disk full, schema drift, half-open tools.

The product promise is only as strong as those surfaces.

---

## 7. The product boundary

The agent evidence stack has distinct responsibilities:

| Layer | Responsibility |
|-------|----------------|
| Agent / harness | Reasoning, tool use, live session UX |
| Native store | Provider-owned live history |
| **trace-vault** | Read-only collection, sealing, reconstruction, verify, privacy, export |
| Operator tools | Policy, review, compliance workflows on top of the vault |
| Optional search/RAG products | Retrieval over **exports** or derived views—not ownership of raw |

Concepts such as “company”, “project”, “ticket”, or “customer” are not core engine primitives. They may appear in payload content or operator metadata. The vault remains an **evidence engine**, not a domain CRM.

---

## 8. Non-negotiable invariants

1. **Native stores remain authoritative** — collection is read-only; never mutate provider files or DBs.  
2. **Zero silent drops** — every observed record is accounted.  
3. **Lossless raw provenance** — raw evidence + coordinates + content hashes are immutable once sealed.  
4. **Deterministic rebuild** — derived projections can be reconstructed from raw/canonical.  
5. **Copied history is not double-counted as unique executions.**  
6. **Privacy by default** — private FS modes; redacted search; no telemetry; support bundles exclude raw.  
7. **Fail closed** — encryption without key, path escape, verify hard failures, restore adopt gates.  
8. **Publication is human-only** — no automation may make the repo public or publish packages without repository maintainer approval.  
9. **Claims require evidence** — RC language tracks the claim matrix; alpha does not pretend to be sole archive until gates say so.

---

## 9. Core capabilities (product interior)

These belong inside the product because they are necessary for trustworthy evidence:

### 9.1 Installation & roots
- stable installation identity  
- authorized discovery roots  
- path confinement and portable paths  

### 9.2 Ingest
- provider discovery  
- JSONL byte cursors with prefix commitments  
- SQLite online snapshots + high-water / native inventory  
- atomic batch commit of raw + cursor  
- force-rescan / tombstone / quarantine semantics  

### 9.3 Evidence model
- raw records and blobs  
- canonical sessions / events / tools / occurrences  
- correlations and copied ancestry  
- schema fingerprints and parser versions  

### 9.4 Derived projections
- turns, branches, file effects, repositories  
- usage extraction (honest about non-invoice confidence)  
- redacted FTS / search docs  

### 9.5 Trust operations
- `verify` (hard integrity vs incompleteness)  
- backup / restore with integrity gates  
- rebuild derived  
- provenance delete + tombstones + blob outbox  
- optional blob encryption  
- support bundle redaction  

### 9.6 Operator interface
- CLI as the primary surface  
- machine-readable JSON for automation  
- adapter registry and conformance fixtures  

---

## 10. Storage philosophy

### 10.1 Sealed evidence is sacred
Raw payloads (inline or blob), hashes, coordinates, and parse state are the permanent record of what was observed.

### 10.2 Live natives are mutable
A provider may rewrite, vacuum, or delete. The vault’s job is not to keep natives frozen; it is to keep **what it sealed**.

### 10.3 Operational state is not the product
Locks, cursors, snapshots, and caches accelerate collection. They must not become a second source of truth that diverges silently from sealed raw.

### 10.4 SQLite is a deliberate choice
One local file (plus blobs) is understandable, backupable, and inspectable. The vault should remain operable with ordinary operator tools, not require a distributed cluster to be useful.

---

## 11. Security and privacy philosophy

- **Private, offline-capable core.** Network is not part of the default product surface.  
- **Least privilege filesystem defaults** (owner-only vault roots and sensitive files).  
- **No telemetry.**  
- **Redact before index.** Search must not become a secret-exfiltration channel by default.  
- **Deletion is a product feature**, not a SQL tip. Provenance-scoped delete must not resurrect via rebuild.  
- **Encryption is optional and fail-closed** when enabled.  
- **Threat model is written down** and treated as real: hostile paths, hostile payloads, compromised support bundles, disk full, concurrent access.

---

## 12. Correctness is the primary performance feature

Speed matters only after accounting is correct.

It is better to:

- refuse a restore  
- hard-fail verify  
- quarantine a corrupt record  
- skip a soak step on low disk  

…than to report `ok` while silently losing history.

Performance work (batch sizes, sampling caps, status caches, incremental verify) is welcome when it **does not** trade away invariants. When in doubt, prefer exactness under a full-integrity flag over a prettier default.

---

## 13. Quality bar

`trace-vault` should be held to infrastructure standards:

- deterministic IDs and encodings where the product claims them  
- crash-safe cursor advancement  
- property / differential / fault-injection tests for integrity boundaries  
- fixture-backed provider conformance  
- CI hard gates (tests, clippy, deny, dogfood qualify, backup/restore drills)  
- honest status language: alpha is alpha; sole archive requires soak + human gates  

Documentation must not invent product surfaces that do not exist.

---

## 14. Relationship to search, memory, and agents

| System | Role relative to trace-vault |
|--------|------------------------------|
| Agent harness | Produces native traces; never replaced |
| Vector / RAG product | May consume **exports**; must not own raw sealing |
| Note / wiki tools (e.g. mdkeeper) | Orthogonal write planes for human knowledge |
| SIEM / observability | Different domain (ops telemetry vs agent work evidence) |

`trace-vault` may later expose MCP or SDK read surfaces. Those are **access adapters**, not a license to become an agent runtime.

---

## 15. Non-goals in detail

### Hosted multi-tenant memory SaaS
Not the core. Local ownership is the point.

### Becoming the agent
No planning, no tool execution, no model routing.

### Perfect provider fidelity forever without pins
Adapters track known schemas. Unknown drift is quarantined or fails visibly—not silently “best effort merged.”

### Invoice-grade cost accounting as a launch claim
Usage extraction is operationally useful and must be labeled when provisional.

### Windows-first parity as a release blocker
macOS and Linux are primary; Windows may be experimental until proven.

### Silent sole-archive marketing
Until soak, integrity, and human publication gates close, do not claim irreplaceable live histories should live only in the vault.

---

## 16. How we decide whether a feature belongs

A proposed feature belongs in `trace-vault` only when the answer is predominantly yes:

1. Does it make agent evidence safer, more complete, more inspectable, or more recoverable?  
2. Does it preserve native stores as authoritative?  
3. Does it strengthen zero-silent-drop accounting or rebuildability?  
4. Is it useful across many providers rather than one vendor’s product roadmap?  
5. Can its behavior be specified without an LLM?  
6. Can it fail closed?  
7. Can it be proven with fixtures, verify, fault injection, or restore drills?  
8. Does it belong to the **evidence plane** rather than reasoning, RAG, or harness control?  
9. Does it keep the default local binary offline, private, and understandable?  
10. Does it strengthen the focused product rather than merely expanding surface area?

If a feature fails this test, it should live in another project or compose externally.

---

## 17. What success looks like

`trace-vault` succeeds when:

- an operator can point it at real agent homes and ingest without writing to natives  
- every observed record is accounted in verify and ingest stats  
- rebuild does not resurrect tombstoned content  
- copies of history do not inflate unique execution counts  
- search does not index secrets by default  
- backup → restore → verify is a routine drill, not a prayer  
- a multi-GB vault remains operable without lying about integrity  
- provider adapters fail visibly on schema drift  
- CI and dogfood gates block false release claims  
- users trust it enough to keep sensitive agent work in a **local** vault—and still know when **not** to treat it as sole archive  

---

## 18. The long-term moat

The moat is not “yet another SQLite app” or “we support N providers.”

It is the combination of:

1. read-only multi-provider capture that does not steal native authority  
2. sealed raw with exact coordinates and content hashes  
3. zero-silent-drop accounting  
4. occurrence-aware dedup of copied history  
5. rebuildable derived layers  
6. provenance-scoped privacy deletion that survives rebuild  
7. restore/verify gates that refuse to adopt corrupted vaults  
8. a growing adversarial fixture, fault, and soak corpus  
9. ruthless product boundary against memory/RAG/harness scope creep  

That combination makes `trace-vault` a trustworthy **evidence primitive** other systems can build on—not another opaque “agent memory” product operators must adopt wholesale.

---

## 19. North star

`trace-vault` should be the smallest complete system that lets operators keep **accountable local evidence of agent work**.

Not a brain.  
Not a harness.  
Not a cloud.  
Not a vector store.

It is the sealed ledger, reconstruction engine, and privacy boundary for what agents did.

> **Native tools stay live. Evidence stays local. Nothing silent. Nothing proprietary by force.**

