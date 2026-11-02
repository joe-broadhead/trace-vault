# Provider: Prime

| Field | Value |
|-------|--------|
| Adapter | `prime` |
| Source kind | `jsonl_file` |
| Fingerprint | `prime-jsonl-v1` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/prime/sess-prime-1.jsonl` |
| Class | **Supported** |

Schema-checked against `prime-agent` 0.10.0 (key names). The CLI on disk is `prime-agent`; harness-relay's agent name is `prime`.

## Discovery

Store directories match whole path components, and name rules read only the
path below the walk root, never the absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.prime/agent/sessions/**/*.jsonl` and `~/.prime/agent/sessions-archive/**/*.jsonl`. A `.jsonl` file in a `.prime` store (or the fixture layout `providers/prime`) is Prime, whether the walk root is one of those session directories or a directory above them. Enroll and `context-pack --refresh` walk only the two session directories, so logs, auth, and `session-artifacts` under `~/.prime` are not read; a root of `~/.prime` itself reads every `.jsonl` file under it as Prime. `.json` sidecars are indexes and are not ingested.

## What is stored

A `session` line names the session and is stored as that session's metadata. Later lines stay in the same session and do not wipe that metadata. If the session line has no id, the file stem is the native id. `parentId` is the previous event, not another session. `rlmDepth` is not a child session.

Tool calls are `message.content[]` items with `type: toolCall`. A `toolResult` message pairs on `toolCallId`. Its status is `message.details.status` (`ok` or `error`) when that field is present, otherwise `result`.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Prime session.
