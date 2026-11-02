# CLI reference

```text
trace-vault [GLOBAL OPTIONS] <COMMAND> [OPTIONS]
```

This page lists every command and flag of the `trace-vault` binary.
`trace-vault --help` and `trace-vault <COMMAND> --help` print the same surface;
a test (`crates/tv-cli/src/docs_drift.rs`) fails when a command or flag is
missing here. Exit codes are on [their own page](exit-codes.md), and the
environment variables on [Environment](environment.md).

## Global options

These go before or after the command name.

| Option | Default | Meaning |
|---|---|---|
| `--vault <DIR>` | `~/.trace-vault`, or `TRACE_VAULT_DIR` | The vault directory. |
| `--json` | off | Print one pretty-printed JSON document on stdout. |
| `--ndjson` | off | Print newline-delimited JSON. A command that returns a list (`sessions`, `search`, `repositories`, `files`, `adapters`, `config`) prints one element per line; any other command prints one line. Cannot be combined with `--json`. |
| `--lock-timeout <SECONDS>` | `5` | How long a write command waits for another process to release `vault.lock`. `0` tries once. When the wait runs out the command exits 75. |
| `-h`, `--help` | | Print help. `--help` also prints the exit codes and environment. |
| `-V`, `--version` | | Print the version. |

## Reading and writing

Only one process writes to a vault at a time. A write command holds the
exclusive OS file lock `vault.lock` until it exits; a second writer waits up to
`--lock-timeout` seconds and then exits 75. The kernel releases the lock when
its holder exits, including after `kill -9`. Never delete `vault.lock`: a new
writer could then lock a fresh file while the old holder is still writing.

Read commands take no lock. They open SQLite read-only and see the last
committed state, so they work while `sync`, `watch` or an enrolled job is
writing. These commands only read:

`status`, `verify`, `doctor`, `discover`, `search`, `sessions`, `session`,
`lineage`, `repositories`, `files`, `usage`, `export`, `context-pack` (without
`--refresh`), `enroll` (preview), `enrollment`, `config` (without `--set`),
`tombstones` (without `--purge-expired`), `encrypt-key --status`, and the
`--dry-run` forms of `rebuild`, `gc`, `retention`, `delete` and
`encrypt-key --reencrypt`.

`adapters`, `conformance` and `completions` do not open a vault. Every other
command writes. A read command on a vault written by an older trace-vault
upgrades the schema once; that one open is a write and waits for the lock.

Read commands need an existing vault. `init`, `ingest`, `sync --root`,
`watch --root`, `enroll --commit`, `context-pack --refresh`, `config --set`,
and the enabling form of `encrypt-key` create one when it does not exist.
`restore` creates only its `--to`.

---

## Collecting traces

### `init`

Create an empty vault: the directory (mode `0700`) and `vault.sqlite3`
(mode `0600`). Running it on an existing vault upgrades its schema if needed
and changes nothing else.

```text
trace-vault init
```

### `discover`

List the sources under each root and how each file was classified, without
ingesting anything. Reads the vault's exclusion settings when a vault exists.

```text
trace-vault discover --root <DIR>... [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--root <DIR>` | required | A directory to walk. Repeatable. The home directory, a directory containing it, and a filesystem mount point are refused. |
| `--provider <ID>` | all | Read the roots with this provider's adapter only. Repeatable. |
| `--include-unrecognized` | off | Also list `.jsonl` and SQLite files no provider claims, as `reference` sources. Without it they are skipped and counted. |

How files are classified: [Discovery](../providers/SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

### `ingest`

Ingest every source under each root, then rebuild the derived projections. The
roots are recorded as tracked, so a later `sync` re-reads them. A `--root`
that does not exist is refused. Exits 2 when a source failed or every source
was skipped.

```text
trace-vault ingest --root <DIR>... [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--root <DIR>` | required | A directory to walk; it must exist. Repeatable. Point it at a provider's session directory, such as `~/.claude/projects`. |
| `--provider <ID>` | all | Read the roots with this provider's adapter only. Repeatable. |
| `--batch-size <N>` | `64` | Records per committed batch. |
| `--fail-fast` | off | Stop at the first source that fails instead of continuing with the rest. |
| `--force-rescan` | off | Reset the cursors of the sources found and read them from the start. Also lifts the tombstones of re-observed records (see [Deleting data](../guides/deleting-data.md#lifting-a-tombstone)). |
| `--rebuild` | on | Rebuild derived projections after the ingest. |
| `--no-rebuild` | off | Skip the rebuild. Run `rebuild` (or `sync`) later. The last of `--rebuild`/`--no-rebuild` wins. |
| `--include-unrecognized` | off | Also ingest `.jsonl` and SQLite files no provider claims, with the generic `reference` adapters. |

A large first ingest stops each source after 10,000 batches in one pass and
reports it as `partial`; the next pass continues from the cursor.

### `sync`

Re-ingest incrementally. Cursors mean only new or changed data is read, and
the derived rebuild runs only when something new was stored.

```text
trace-vault sync [OPTIONS]
trace-vault sync --enrolled [--root <DIR>...]
```

| Option | Default | Meaning |
|---|---|---|
| `--root <DIR>` | tracked roots | Without `--enrolled`: read these roots and track them; each must exist. With `--enrolled`: read only these roots of the enrolled set (each must already be in it). Repeatable. |
| `--provider <ID>` | all | Read the roots with this provider's adapter only. Repeatable. |
| `--batch-size <N>` | `64` | Records per committed batch. |
| `--enrolled` | off | Re-resolve `enrollment.json` and ingest its roots, each with its own provider, without recording them as tracked. This is what the scheduled job runs. |
| `--include-unrecognized` | off | As for `ingest`. Not allowed with `--enrolled`. |

Without `--root` and `--enrolled`, `sync` reads the roots this vault already
tracks; when it tracks none it prints how to start and exits 0. Roots that
`enroll` resolved are not tracked roots, so an enrolled vault refreshes with
`sync --enrolled`.

`sync --enrolled` is meant for a scheduler: it exits 0 when the vault is not
enrolled, when every provider is still inside its `--provider-interval`, and
when another writer holds the lock (it logs `event=lock_busy`; the next run
catches up). It completes an interrupted bootstrap after its first clean pass
over every enrolled root.

### `watch`

A foreground loop that runs `sync` over the tracked roots every few seconds
until you stop it (Ctrl-C). It is not a background service. A pass that finds
the vault busy is skipped.

```text
trace-vault watch [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--root <DIR>` | tracked roots | Watch these roots instead, and track them; each must exist. Repeatable. |
| `--provider <ID>` | all | Read the roots with this provider's adapter only. Repeatable. |
| `--interval-secs <N>` | `5` | Seconds between passes. Minimum 1. |
| `--once` | off | Run one pass and exit with its code (2 on a source error, 75 when busy). |
| `--batch-size <N>` | `64` | Records per committed batch. |
| `--include-unrecognized` | off | As for `ingest`. |

### `enroll`

Find the agent session stores on this machine. Without `--commit` it only
prints what it would enroll and reads no session content. With `--commit` it
writes `enrollment.json`, installs a per-user scheduled job (unless
`--no-supervisor` is given or the host is Windows), and ingests every enrolled
root once. Details: [Keeping the vault fresh](../guides/keeping-fresh.md#enroll).

```text
trace-vault enroll [--commit] [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--commit` | off | Write the policy, install the job and ingest. Without it, preview only. |
| `--dry-run` | off | Preview only. Wins over `--commit`. |
| `--include-bots` | off | Also resolve the harness-relay bot stores (OpenCode, Pi Durable, dsh and OpenClaw) named by `~/.harness-relay/bots/*.toml`. |
| `--provider <ID>` | all | Enroll only these providers. Repeatable. `claude` is stored as `claude-code`, `opencode2` as `opencode`. |
| `--root <DIR>` | none | An extra root to enroll. Repeatable. Refused when it does not exist, or is the home directory or the filesystem root. |
| `--exclude-root <DIR>` | none | A resolved root to leave out. Repeatable. |
| `--interval-secs <N>` | `60` | The scheduled job's period. Minimum 15. |
| `--provider-interval <ID=N>` | none | A longer interval for one provider, in seconds (minimum 15). Repeatable. `sync --enrolled` skips that provider until its interval has passed; the job itself still runs every `--interval-secs`. |
| `--no-supervisor` | off | Do not install the scheduled job. The policy is still written. |

Exits 0 on success, 2 when a source failed or the rebuild failed, 75 when the
vault is busy, and 1 when the job could not be installed (2 if the pass also
had errors).

### `enrollment`

Print the enrollment policy, the roots it resolves to now, the scheduled job,
and the last run. Fails when the vault is not enrolled.

```text
trace-vault enrollment
```

### `unenroll`

Remove the scheduled job recorded in `enrollment.json`, then delete
`enrollment.json`, `enrollment-attempts.json`, `supervisor.log` and
`supervisor.log.1`. The vault and its evidence stay.

```text
trace-vault unenroll
```

### `config`

Show or set vault configuration keys. With no option, list every key.

```text
trace-vault config
trace-vault config --get <KEY>
trace-vault config --set <KEY> --value <VALUE>
```

| Option | Default | Meaning |
|---|---|---|
| `--get <KEY>` | | Print one key. |
| `--set <KEY>` | | Set a key. Requires `--value`. |
| `--value <VALUE>` | | The value for `--set`. |

The keys trace-vault reads are listed in
[Vault directory](vault-directory.md#configuration-keys).

---

## Inspecting the vault

### `status`

Counts of installations, sources, raw records, sessions, events, blobs and
quarantined records, the last ingest run, and each provider's newest cursor
time. Counts come from a cache that every committed batch updates.

```text
trace-vault status [--exact]
```

| Option | Default | Meaning |
|---|---|---|
| `--exact` | off | Recount every table instead of reading the cache. Slow on a large vault. |

### `verify`

Check the vault without changing it: SQLite integrity, foreign keys, raw and
blob hashes, cursor and batch continuity, JSONL byte ranges, SQLite high-water
marks, tool and edge references, tombstoned content in search, handoff
lineage, and sealed rows. Exits 0 when clean, 2 for incompleteness only (for
example an open tool call), and 3 for a hard failure. What each check means:
[Data model](data-model.md#verify).

```text
trace-vault verify [--full]
```

| Option | Default | Meaning |
|---|---|---|
| `--full` | off | Run SQLite's full `integrity_check` and scan every row. By default a large vault gets `quick_check` and scans capped at 250,000 rows. |

### `doctor`

Print whether the vault opens, a `verify` summary, the size of the search
index, and the adapter list. Always exits 0; a vault that cannot be opened is
reported as `vault_unavailable`.

```text
trace-vault doctor
```

### `adapters`

List the adapters' capability manifests: provider, parser version, source
kinds, schema fingerprints and capability flags. Includes the test-only
`reference` and `reference-sqlite` adapters. Does not open a vault.

```text
trace-vault adapters
```

### `conformance`

Run every adapter against its embedded synthetic fixtures. Exits 4 when a case
fails. Does not open a vault or read any real session.

```text
trace-vault conformance
```

### `search`

Full-text search over the redacted search index. Each term is matched as a
phrase, so `src/main.rs` and `foo-bar` work; a query with no searchable word is
an error. Encrypted records are not indexed unless `index_sealed_payloads` is
on.

```text
trace-vault search <QUERY> [--limit <N>]
```

| Option | Default | Meaning |
|---|---|---|
| `<QUERY>` | required | The search terms. |
| `--limit <N>` | `20` | Most hits to print. |

### `sessions`

List sessions, newest first by event time. A session with no timestamps sorts
after every dated one. Each row shows the provider, event and turn counts, the
native session id, and the id and path of the source it was first observed
in. That `source_id` is what `delete --source-id` takes.

```text
trace-vault sessions [--limit <N>]
```

| Option | Default | Meaning |
|---|---|---|
| `--limit <N>` | `50` | Most sessions to print. |

### `session`

Show one session by vault session id or native session id, as JSON: its
times, metadata, the raw record that opened it, and its `source_id` and
`source_path`. Exits 5 when none matches.

```text
trace-vault session <ID>
```

| Option | Default | Meaning |
|---|---|---|
| `<ID>` | required | A vault session id (`sess_…`) or a native session id. |

### `lineage`

Show a session's events with their parents, its branches, correlations and
tool executions. Exits 5 when no session matches.

```text
trace-vault lineage <SESSION_ID>
```

| Option | Default | Meaning |
|---|---|---|
| `<SESSION_ID>` | required | A vault session id or a native session id. |

### `repositories`

List the repositories the sessions worked in.

```text
trace-vault repositories [--limit <N>]
```

| Option | Default | Meaning |
|---|---|---|
| `--limit <N>` | `50` | Most rows to print. |

### `files`

List file effects: the files tools read or changed.

```text
trace-vault files [--limit <N>]
```

| Option | Default | Meaning |
|---|---|---|
| `--limit <N>` | `50` | Most rows to print. |

### `usage`

Token and cost totals, and a per-session, per-model breakdown, from the usage
the providers recorded. Estimated costs come from built-in price snapshots and
are approximate; Grok's native cost scale is provisional.

```text
trace-vault usage
```

---

## Context Packs

### `context-pack`

Build a bounded, deterministic Context Pack from one or more sessions, so
another agent harness can continue the work. At least one selector is
required (exit 64 without one). Exits 5 when no selector matched a session,
including `<provider>:latest` when that provider has no ingested session. A selector that does not resolve while another does is recorded in
the pack as an `origin` elision. Guide: [Context Packs](../guides/context-packs.md);
contract: [Context Pack v1](../contracts/context-pack.md).

```text
trace-vault context-pack (--session <ID> | --native-session <PROVIDER:ID> | --logical-session <ID>)... [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--session <ID>` | | A vault or native session id. Repeatable. |
| `--native-session <PROVIDER:ID>` | | A provider and native session id. `<provider>:latest` is that provider's newest ingested session. `claude` means `claude-code`. Repeatable. |
| `--logical-session <ID>` | | Every session tagged with this logical session id. |
| `--budget-tokens <N>` | `12000` | Soft budget, counted as bytes / 4. Drops the oldest turns first and keeps at least one. |
| `--max-pack-bytes <N>` | `262144` | Hard cap on the compact JSON size. Drops `working_state`, then turns. |
| `--redaction <POLICY>` | `default` | `default` masks known credential formats; `strict` also masks random-looking tokens; `none` masks nothing. |
| `--include-tool-output` | off | Include tool output as `untrusted_tool_output` turns. |
| `--include-file-effects` | on | Include `working_state`: the files, tools and repositories the sessions touched. |
| `--no-file-effects` | off | Leave out `working_state`; its bytes go to turns. The last of the two flags wins. |
| `--format <FORMAT>` | `json` | `json` or `markdown` (for reading; not a wire format). |
| `--out <FILE>` | stdout | Write the pack to this file (mode `0600`). |
| `--refresh` | off | Ingest first: the origin providers' own stores plus the roots this vault tracks. A refresh that fails or finds the vault busy prints `warn: refresh skipped: …` and the pack is built from what is already ingested. |
| `--refresh-root <DIR>` | | With `--refresh`, ingest only these roots. Repeatable. |

---

## Maintenance

### `rebuild`

Wipe and rebuild the derived projections (turns, branches, correlations,
usage, file effects, repositories and the search index) from the raw and
canonical layers.

```text
trace-vault rebuild [--dry-run]
```

| Option | Default | Meaning |
|---|---|---|
| `--dry-run` | off | Print what would be rebuilt; change nothing. |

### `gc`

Remove blob files no record references, and temporary files left by
interrupted blob writes.

```text
trace-vault gc [--dry-run]
```

| Option | Default | Meaning |
|---|---|---|
| `--dry-run` | off | Report what would be removed; remove nothing. |

### `retention`

Mark quarantined records older than the cutoff as `excluded`. It does not
delete anything and frees no space; use `delete` for that.

```text
trace-vault retention [--older-than-days <N>] [--dry-run]
```

| Option | Default | Meaning |
|---|---|---|
| `--older-than-days <N>` | `90` | Age cutoff in days. |
| `--dry-run` | off | Count what would change; change nothing. |

### `delete`

Delete evidence by provenance: redact the raw record's body, remove its
events, tools, edges and search documents, record a tombstone so a re-ingest
cannot bring it back, and cascade to handoff seeds that embed it. Blob files
are removed after the database commit. Native stores are never touched. Exits
2 when the database rows are redacted but removing a blob file is still
pending or failed (`deletion_state` says which). Guide:
[Deleting data](../guides/deleting-data.md).

```text
trace-vault delete (--raw-record-id <ID> | --source-id <ID>) [OPTIONS]
```

| Option | Default | Meaning |
|---|---|---|
| `--raw-record-id <ID>` | | Delete one raw record. |
| `--source-id <ID>` | | Delete every raw record of one source object: the `source_id` that `sessions` and `session` print. |
| `--expires-in-days <N>` | never | Let the tombstone expire after this many days. Without it the tombstone stays until `ingest --force-rescan` re-reads the record. |
| `--dry-run` | off | Print the plan; change nothing. |

### `tombstones`

List tombstones, active and expired.

```text
trace-vault tombstones [--purge-expired]
```

| Option | Default | Meaning |
|---|---|---|
| `--purge-expired` | off | Remove expired tombstones first. |

---

## Backup, export and security

### `backup`

Copy the database (with SQLite's online backup) and the blob files into a
directory: `vault-backup-<id>.sqlite3`, `vault-backup-<id>.manifest.json` and
`blobs-<id>/`. The encryption key is not copied unless you ask, and a warning
says so. Guide: [Backup and restore](../guides/backup-and-restore.md).

```text
trace-vault backup --out <DIR> [--include-key]
```

| Option | Default | Meaning |
|---|---|---|
| `--out <DIR>` | required | Where to write the backup. |
| `--include-key` | off | Also copy the encryption key to `keys-<id>/master.key`. Anyone who can read the backup can then decrypt it. |

### `restore`

Restore a backup into a vault directory. The backup is staged, verified with a
full integrity check, rebuilt and re-projected through the adapters before
anything is adopted; a failure leaves the destination untouched. An existing
destination is moved aside to `<name>.pre-restore-<id>` and kept.

```text
trace-vault [--vault <DIR>] restore --from <FILE> --to <DIR>
```

| Option | Default | Meaning |
|---|---|---|
| `--from <FILE>` | required | The `vault-backup-<id>.sqlite3` file. Its `blobs-<id>/` (and `keys-<id>/`) must sit beside it. |
| `--to <DIR>` | required | The vault directory to create or replace. |

`restore` does not open the vault named by `--vault`: it neither creates it nor
waits for a sync writing to it. It only reads that vault's `keys/master.key`, as
one of the places an in-vault key is looked for. It exits 75 when another
process holds the lock of an existing `--to`; nothing is moved.

### `export`

Write the vault's sessions, events, correlations and turns as JSON files with
a manifest. Raw payloads are left out unless you ask.

```text
trace-vault export --out <DIR> [--include-raw] [--ndjson-events]
```

| Option | Default | Meaning |
|---|---|---|
| `--out <DIR>` | required | Where to write the export. |
| `--include-raw` | off | Also write `raw_records.json` with the raw payloads. With `--ndjson-events`, write event payloads unredacted. |
| `--ndjson-events` | off | Instead of the bundle, write `events.ndjson` (one event per line, payloads redacted, mode `0600`). |

### `support-bundle`

Write `support-bundle.json` for a bug report: status, a verify summary,
configuration with secret-looking values redacted, and the 200 most recent
audit entries with redacted details. It holds no raw payloads, but read it
before you share it.

```text
trace-vault support-bundle --out <DIR>
```

| Option | Default | Meaning |
|---|---|---|
| `--out <DIR>` | required | Where to write the bundle. |

### `encrypt-key`

Turn on AES-256-GCM encryption of oversized records, inspect it, or change
where the key lives. Guide: [Encryption](../guides/encryption.md); decision:
[ADR 0012](../adr/0012-encryption-at-rest.md).

```text
trace-vault encrypt-key [--key-file <PATH> | --keychain [--keychain-service <S>] [--keychain-account <A>]]
trace-vault encrypt-key --status
trace-vault encrypt-key --reencrypt [--dry-run]
```

| Option | Default | Meaning |
|---|---|---|
| `--key-file <PATH>` | | Keep the key in this file: an absolute path outside the vault. An existing file is adopted; otherwise a new key is written with mode `0600`. On an encrypted vault, moves the existing key there. |
| `--keychain` | | Keep the key in the macOS login keychain (read and written with `/usr/bin/security`). On an encrypted vault, moves the existing key there. |
| `--keychain-service <S>` | `trace-vault` | Keychain service name. |
| `--keychain-account <A>` | the vault path | Keychain account name. |
| `--status` | | Show whether encryption is on, the key source and fingerprint, and leftover plaintext. Exits 3 when encryption is on and the key is missing or does not match the pinned fingerprint. |
| `--reencrypt` | | Encrypt blobs and seal database copies written before encryption was enabled. |
| `--dry-run` | off | With `--reencrypt`: report what would change. |

Without `--key-file` or `--keychain`, enabling keeps the key in
`keys/master.key` inside the vault, which protects only copies of the vault
that leave without `keys/`.

### `completions`

Print a shell completion script.

```text
trace-vault completions <SHELL>
```

| Option | Default | Meaning |
|---|---|---|
| `<SHELL>` | required | `bash`, `zsh` or `fish`. |
