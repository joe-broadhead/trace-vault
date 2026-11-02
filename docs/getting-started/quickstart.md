# Quickstart

This takes about five minutes. It assumes `trace-vault` is on your `PATH`
([Install](install.md)) and that you use at least one supported agent, such as
Claude Code, Codex or Pi.

trace-vault only **reads** your agents' session files. Everything it stores
goes into one directory, `~/.trace-vault` by default (`--vault` or
`TRACE_VAULT_DIR` to change it), readable only by you.

## 1. See what would be collected

```sh
trace-vault enroll
```

This is a preview. It lists each agent's session directory found on this
machine (for example `~/.claude/projects`, `~/.codex/sessions`,
`~/.pi/agent/sessions`) and the ones that are missing. It reads no session
content and writes nothing. To leave a provider out, pass `--provider` for the
ones you want, or `--exclude-root <DIR>`.

## 2. Collect

```sh
trace-vault enroll --commit
```

This creates the vault, ingests every listed directory, and installs a small
per-user scheduled job (launchd on macOS, a systemd user timer on Linux) that
runs `trace-vault sync --enrolled` every 60 seconds so the vault stays current.
The job runs, ingests what changed, and exits; nothing stays resident.

Prefer to run it yourself? Use `trace-vault enroll --commit --no-supervisor`,
then `trace-vault sync --enrolled` whenever you want to catch up. Or skip
enrollment and name the directories:

```sh
trace-vault ingest --root ~/.claude/projects --root ~/.codex/sessions --root ~/.pi/agent/sessions
trace-vault sync          # later: re-reads only what changed in those roots
```

Point `--root` at a session directory, not your whole home: trace-vault refuses
the home directory, a directory containing it, and mount points. Files no
provider recognises are skipped and counted as `unrecognized`.

## 3. Look around

```sh
trace-vault status                    # counts, last run, newest data per provider
trace-vault sessions --limit 20       # newest sessions first, with their source files
trace-vault search "migration"        # full-text search over redacted text
trace-vault session <id>              # one session (vault id or the agent's own id)
trace-vault usage                     # tokens and costs the agents recorded
```

## 4. Check it

```sh
trace-vault verify
```

| Exit | Meaning |
|---|---|
| 0 | Clean. |
| 2 | Clean, with incompleteness notes. Normal on live data: an agent that was interrupted leaves a tool call without its result. |
| 3 | A hard integrity failure. See [Troubleshooting](../guides/troubleshooting.md#verify-exits-3). |

`verify` only reads; it never repairs anything.

## 5. Back it up

```sh
trace-vault backup --out ~/Backups/trace-vault
```

Keep your agents' own session files as well: trace-vault is a searchable,
verifiable copy, not a replacement for them. See
[Limitations](../concepts/limitations.md).

## Undo

```sh
trace-vault unenroll      # removes the scheduled job and the policy; keeps the vault
rm -rf ~/.trace-vault     # deletes the vault
```

## Next

- [Keeping the vault fresh](../guides/keeping-fresh.md): enrollment, `sync`,
  `watch`, your own scheduler.
- [Context Packs](../guides/context-packs.md): hand a session to another agent
  harness.
- [Encryption](../guides/encryption.md): encrypt large records, with the key
  outside the vault.
- [CLI reference](../reference/cli.md) and [exit codes](../reference/exit-codes.md).
- Something wrong? [Troubleshooting](../guides/troubleshooting.md), or run
  `trace-vault doctor`.
