# Glossary

| Term | Meaning |
|------|---------|
| **Provider** | An agent harness whose session store trace-vault reads, such as `claude-code` or `opencode`. |
| **Adapter** | The code that reads one provider's store and turns it into raw records and canonical rows. |
| **Source** | One file or database discovered under a root: a JSONL session file or a SQLite store. |
| **Root** | A directory trace-vault walks to find sources. |
| **Tracked root** | A root recorded in the vault by `ingest` or `sync --root`, which a plain `sync` re-reads. |
| **Enrollment** | The opt-in policy in `enrollment.json`, written by `enroll --commit`: which providers and roots to read, and how often. |
| **Supervisor** | The per-user scheduled job (launchd or a systemd user timer) that `enroll --commit` installs to run `sync --enrolled`. It runs and exits; nothing stays resident. |
| **Bootstrap** | The first enrolled pass. `in_progress` until a pass over every enrolled root succeeds, then `complete`. |
| **Installation** | A stable per-vault id (`inst_…`), with the host and user recorded as metadata. |
| **Cursor** | How far a source has been read: a byte offset for JSONL, a high-water row id per table for SQLite. |
| **Generation** | Bumped when a source file is replaced or shrinks, so its coordinates never collide with the old file's. |
| **High-water mark** | The largest row id read from a SQLite table. |
| **Snapshot** | A temporary copy of a live SQLite store, made with the online backup API, that a pass reads instead of the live file. |
| **Coordinate** | Where a raw record came from: `byte:{start}-{end}:g{n}` or `{table}:rowid:{n}:g{n}`. |
| **Raw record** | The exact bytes observed at one coordinate, with their SHA-256 content hash. |
| **Blob** | A raw payload over 64 KiB, stored as a file named by its hash. |
| **Quarantine** | A raw record kept but not trusted for the canonical layer, for example a line that does not parse. |
| **Canonical** | The normalised model shared by every provider: sessions, events, edges, tool executions, occurrences. |
| **Occurrence** | One observation of content. The same content in several sessions is several occurrences, not several executions. |
| **Correlation** | A link between events or sessions, such as the same content or a tool call and its result. Never a merge. |
| **Derived** | Projections rebuilt from raw and canonical data: turns, branches, usage, file effects, repositories, search. |
| **Turn** | A derived user or assistant step. |
| **Tool execution** | A tool call paired with its result. |
| **File effect** | A file a tool read or changed. |
| **Usage record** | Tokens and cost a provider reported for a model call. |
| **Schema fingerprint** | An adapter's identifier for the shape of a source it read, used to notice format drift. |
| **Tombstone** | A record of a deletion by provenance, which stops the deleted record coming back on re-ingest or rebuild. `delete` also redacts the raw body; it is not a soft delete. |
| **Exclusion** | A record marked `excluded` (by `retention`) or skipped at discovery (by `exclude_providers` or `exclude_path_substrings`). |
| **Sealed** | An encrypted record's database copy: a pointer to its encrypted blob, or ciphertext, instead of plaintext. |
| **Context Pack** | A bounded, deterministic JSON projection of one or more sessions, for continuing the work in another harness. |
| **Logical session** | One piece of work that spans several native sessions, possibly in different harnesses. |
| **Segment** | One native session within a logical session. |
| **Handoff marker** | The `[trace-vault:handoff v1 …]` first line a consumer puts at the start of a seeded session. |
| **Handoff edge** | The canonical `handoff` edge ingest creates from a marker, linking the origin session to the seeded one. |
| **Trust label** | Who wrote a Context Pack turn: `user`, `model`, `tool`, `untrusted_tool_output` or `harness_injected`. |
| **GA / Supported** | Provider classes; see [Providers](../providers/SUPPORT_MATRIX.md#classes). |
| **Sole archive** | Using the vault as the only copy of agent history. Not supported; see [Limitations](limitations.md). |
