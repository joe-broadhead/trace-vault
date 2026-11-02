# Concepts

## Evidence graph
Traces are not flat transcripts. Sessions link to events, tool lifecycles, branches, and occurrences (the same native event seen again in a fork/export).

## Layers
- **Source** — where data was found (path, generation, cursor)
- **Raw** — exact bytes/hash/provenance
- **Canonical** — normalized sessions/events/tools
- **Derived** — turns, search, analytics (rebuildable)

## Counting
- Physical re-ingest of unchanged sources: zero new logical records
- A SQLite row updated in place: one new raw observation of the same coordinate; unchanged rows are not read again
- Copied ancestry / same content: may correlate without merging unique executions
- Probable similarity never auto-deletes or suppresses raw evidence

## Privacy
Search indexes only redacted text. Raw remains sealed. Encryption is optional and keys are separate from blobs.
