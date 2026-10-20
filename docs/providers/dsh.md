# Provider: dsh

| Field | Value |
|-------|--------|
| Adapter | `dsh` |
| Source kind | `jsonl_file` |
| Fingerprint | `dsh-session-jsonl-v3` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/dsh/sess-dsh-1/session.v3.jsonl` |
| Support state | **Experimental** |

harness-relay dispatches `dsh` from its agent factory. The on-disk log is `@deepseek-ai/dsh-session-persistence-jsonl`.

## Discovery

A file whose name starts with `session` and whose path contains `/.dsh/` or, for fixtures, `/providers/dsh/`. Other JSONL under `~/.dsh` is not a session. `context-pack --refresh` walks `~/.dsh/storages` when that directory exists.

`.jsonl.zstd`, `.jsonl.zst`, and `.jsonl.gz` are skipped. A skipped compressed frame is not a successful ingest. The default dsh store is zstd, so an uncompressed `session.jsonl` or `session.vN.jsonl` is what this adapter reads.

## What is stored

When the file name starts with `session` and the parent directory is not `storages`, `dsh`, or `sessions`, that directory name is the native session id. Otherwise the file stem is the id.

Each line is `{type, seq, time, data}`. `user/message`, `assistant/message`, `system/message`, and `developer/message` are messages. `tool/call` and `tool/result` pair on `callId` and `message.toolCallId`. Any other event type is stored as an event. It is not dropped.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied dsh log.
