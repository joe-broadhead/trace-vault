# Keeping the vault fresh

trace-vault never runs in the background on its own. Installing the binary
does nothing until you run a command. There are four ways to keep a vault
current; pick one.

| Way | What runs | Good for |
|---|---|---|
| [`enroll --commit`](#enroll) | A per-user OS-scheduled job running `sync --enrolled` every 60 s | Set and forget |
| [`sync`](#sync) | One incremental pass when you run it, or from your own scheduler | Explicit control |
| [`watch`](#watch) | A foreground loop every 5 s until Ctrl-C | A terminal you keep open |
| [`context-pack --refresh`](context-packs.md#keeping-the-pack-fresh) | An ingest of the origin's stores just before a pack is built | Handing a session to another harness |

## What a pass costs

Every pass is incremental:

- A JSONL session file is read from its cursor. An unchanged file is skipped
  without being re-read or re-hashed.
- An unchanged SQLite store (including its `-wal` file) is not copied again.
  A changed store is copied into a temporary snapshot with SQLite's online
  backup, in one step that waits at most 30 seconds for the agent's writer;
  if it cannot finish, the next pass retries. The pass then compares a change
  version for every row and stores only new rows and rows updated in place.
  So a pass over a changed SQLite store costs time proportional to that
  store's size.
- A very large first ingest stops each source after 10,000 batches in one
  pass and reports it as `partial`; the next pass carries on.
- The derived rebuild (search, turns, usage) runs after `sync` and `watch`
  only when something new was stored.

## Enroll

```sh
trace-vault enroll                    # preview: what would be enrolled; reads no session content
trace-vault enroll --commit           # write the policy, install the job, ingest once
trace-vault enrollment                # show the policy, the roots it resolves to now, the last run
trace-vault unenroll                  # remove the job and the policy; the vault stays
```

`enroll` looks for each provider's session directory under your home
directory: `~/.claude/projects`, `~/.codex/sessions` and
`~/.codex/archived_sessions`, `~/.pi/agent/sessions`, `~/.grok/sessions`,
`~/.local/share/opencode`, `~/.hermes`, `~/.openclaw`,
`~/.local/share/goose/sessions`, `~/.prime/agent/sessions` and
`sessions-archive`, `~/.harness-relay/pi-durable/sessions`, and
`~/.dsh/sessions`. `--include-bots` adds the harness-relay bot stores. Each of
these is read only by its own provider's adapter. The full table is in
[Providers](../providers/SUPPORT_MATRIX.md#conventional-discovery-roots).

`enroll` also enrolls the roots this vault already tracks (from earlier
`ingest` or `sync --root` runs) and any `--root` you pass; files under those
are classified one by one, as `ingest` does.

`enroll --commit`:

1. writes `enrollment.json` in the vault with `bootstrap: in_progress`;
2. installs the scheduled job, unless you pass `--no-supervisor` or the host is
   Windows:
    - macOS: a LaunchAgent `~/Library/LaunchAgents/com.trace-vault.sync.<id>.plist`
      with `StartInterval` and `RunAtLoad` false;
    - Linux: `~/.config/systemd/user/trace-vault-sync-<id>.service`
      (`Type=oneshot`) and a `.timer`. A user timer stops when you log out,
      unless you enable lingering yourself;
    - Windows: nothing is installed; it prints a note on scheduling
      `trace-vault sync --enrolled` in Task Scheduler yourself;
3. ingests every enrolled root once and rebuilds the derived projections;
4. marks `bootstrap: complete` when that pass succeeds.

If the first pass is interrupted, the job's next `sync --enrolled` resumes
from the cursors and completes the bootstrap after its first clean pass over
every enrolled root. Running `enroll --commit` again with the same roots also
continues from the cursors.

The job runs `trace-vault --vault <vault> sync --enrolled`. Each run appends
one line per root to `supervisor.log` in the vault, and releases the vault
between roots so other writers are not held up for the whole pass. When
another writer holds the vault it logs `lock_busy` and exits 0; the next run
catches up.

### Per-provider intervals

`--interval-secs` (default 60, minimum 15) is how often the job runs.
`--provider-interval <provider>=<seconds>` (repeatable, minimum 15) makes
`sync --enrolled` skip one provider until that long after its last attempt,
for example to read a large OpenCode store less often:

```sh
trace-vault enroll --commit --provider-interval opencode=600
```

The attempt times are kept in `enrollment-attempts.json` beside the vault
database, and the skip decision does not open the vault.

### Enrolled roots are not tracked roots

`enroll` resolves its roots from `enrollment.json` on every run instead of
recording them in the vault. So on an enrolled vault, refresh with
`trace-vault sync --enrolled`; a plain `trace-vault sync` only knows the roots
you passed to `ingest` or `sync --root` yourself.

## Sync

```sh
trace-vault ingest --root ~/.claude/projects    # once: ingest and track the root
trace-vault sync                                # later: every tracked root, incrementally
trace-vault sync --root ~/.codex/sessions       # add and ingest another root
```

`sync` exits 0 when clean, 2 when a source failed (the others are still
ingested), and 75 when another writer held the vault for the whole
`--lock-timeout`.

### From your own scheduler

You do not need an extra lock around `sync`: the vault allows one writer at a
time, and a second one waits up to `--lock-timeout` seconds and then exits 75.

cron:

```cron
*/15 * * * * /usr/local/bin/trace-vault sync >>"$HOME/.trace-vault-sync.log" 2>&1
```

systemd (user units):

```ini
# ~/.config/systemd/user/trace-vault-sync.service
[Service]
Type=oneshot
ExecStart=%h/.local/bin/trace-vault sync

# ~/.config/systemd/user/trace-vault-sync.timer
[Timer]
OnActiveSec=15min
OnUnitActiveSec=15min

[Install]
WantedBy=timers.target
```

Then `systemctl --user enable --now trace-vault-sync.timer`.

## Watch

```sh
trace-vault watch                    # every tracked root, every 5 s, until Ctrl-C
trace-vault watch --interval-secs 30
trace-vault watch --once             # a single pass; exits like sync
```

`watch` is an ordinary foreground process. A pass that finds the vault busy is
skipped.

## Reading while it writes

Read commands (`status`, `search`, `sessions`, `context-pack`, `verify`, …)
take no lock, so they work while any of the above is writing. They see the
last committed state. See [Reading and writing](../reference/cli.md#reading-and-writing).
