# Provider: dsh

| Field | Value |
|-------|--------|
| Adapter | `dsh` |
| Source kind | `jsonl_file` |
| Fingerprint | `dsh-session-jsonl-v3` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/dsh/sess-dsh-1/session.v3.jsonl` |
| Class | **Supported** |

Schema-checked against `@deepseek-ai/dsh` 0.2.1-rc.2. The writer session format is version 4; the fingerprint string names this parser and stays `dsh-session-jsonl-v3`.

harness-relay dispatches `dsh` from its agent factory. The on-disk log is `@deepseek-ai/dsh-session-persistence-jsonl`.

## Discovery

Store directories match whole path components, and name rules read only the
path below the walk root, never the absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

A canonical generation in a `.dsh` store (or the fixture layout `providers/dsh`), whether the walk root is the store, a directory inside it, or a directory above it, or under a bot `[dsh] home` on a dsh pass:

- `session.jsonl` is generation 0
- `session.vN.jsonl` is generation N, where N matches `[1-9][0-9]*` (no leading zero)
- the same names plus exactly `.jsonl.zstd`

`~/.dsh/storages` is the JSON key-value backend, not the session log. `context-pack --refresh` walks `~/.dsh/sessions` when that directory exists, and `<home>/sessions` for each `[dsh] home` in `~/.harness-relay/bots/*.toml` when that directory exists. That bot `sessions` directory is a dsh tree on a dsh pass: enroll, `sync --enrolled`, `--provider dsh`, or `context-pack --refresh`. A root is not a dsh tree only because its path ends in `/sessions`. Grok, Prime, and Pi Durable use that suffix for their own stores. The `[dsh]` table is the only section read. Comments are ignored. Quoted and bare values are accepted. A leading `~/` expands to the home directory. `~user` is not expanded.

Only the highest generation in a session directory is ingested. Older generations stay on disk and are skipped. A directory that contains both a plain canonical log and a `.jsonl.zstd` canonical log is skipped. `.jsonl.zst` and `.jsonl.gz` are skipped. A skipped file is not a successful ingest.

## What is stored

`.jsonl.zstd` is concatenated, independently decodable, checksummed zstd frames with no dictionary. Complete frames are decoded to plaintext before the JSONL cursor runs. The file fingerprint stays on the compressed bytes, so an append does not reset the source generation when the plaintext prefix is unchanged. A torn final frame is left unread. It is not an error, and a torn prefix inside an earlier frame is not recovered.

A header line `{type:"session", version, id, ...}` sets the native session id to `id`. That is the id harness-relay resumes. `parentSession` stays inside the header metadata and is not `parent_session_id`. Without a header, the native id is the parent directory name when the file name starts with `session` and that directory is not `storages`, `dsh`, `sessions`, or `snapshots`. Otherwise it is the file name.

Each later line is `{type, seq, time, data}`. `user/message`, `assistant/message`, `system/message`, and `developer/message` are messages. `tool/call` and `tool/result` pair on `data.callId` and `data.message.toolCallId`. Any other event type, including ignorable and `plugin:` events, is stored. It is not dropped. The plain fixture has no header, so its native id remains the directory name `sess-dsh-1`.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied dsh log.
