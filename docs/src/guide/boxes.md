# Boxes

A box is a kept thing, not a process: its own `$HOME`, history, logins
and installed tools. Start it and it runs. Stop it and it waits. Start
it again and it picks up where it was. A workspace can have as many as
you like.

```sh
wormhole box                    # first time here: a new box
wormhole box                    # later: the same box again
wormhole box --new --as api     # another box, named api
wormhole box --id api           # that exact box, by id or name
wormhole ps --all               # every box on this machine
wormhole stop api               # end it; the home stays
wormhole rename api web         # rename it
wormhole reset web              # keep the box, empty its home
wormhole remove web             # gone for good
```

## Ids and names

Every box has a 12-character id that never changes. `--as` gives it a
name too, and every command takes either. A name cannot look like an
id, and one name means one box on this machine.

```
$ wormhole ps --all
ID            NAME     ALIAS  STATE         ROLE     AGENT   LAST USED  WORKSPACE
a3f9c1e40b2d  Alphaca  api    running 8213  alphaca  claude  2m         /home/me/proj
7d2e04ab91ff  Alphaca  -      idle          alphaca  claude  3h12m      /home/me/proj
c518bb0d7a34  -        -      idle          -        claude  2d1h       /home/me/notes
```

`NAME` comes from the manifest, and many boxes can share it. `ALIAS` is
your name for exactly one box. `+2` after a workspace means the box has
worked in two more; `wormhole ps <id>` lists them and marks the ones
that are `(gone)`.

`--as` on a box that already has a name renames it. A name another box
already uses is refused.

## What a bare `wormhole box` does

It resumes the most recently used free box of the same role and CLI that
ran in this workspace. If they are all running, it makes a new one. So
the same command gets you the same box, and new boxes come only when you
ask with `--new`.

```sh
$ wormhole box        # box: a3f9c1e40b2d (new)
$ wormhole box        # box: a3f9c1e40b2d (resumed)
$ wormhole box --new  # box: 7d2e04ab91ff (new)
```

A start that fails halfway, on a bad URL or a failed build, still leaves
the box, and the next start resumes it.

The role and the CLI are part of the match. A `rust` start never resumes
a `java` box, and grok and claude are two boxes. A new box with several
CLIs to choose from asks which; `--run` skips the question.
`--role alphaca` and `--role ./roles/alphaca` are the same role, and
moving a fetched role to a newer commit keeps your box. See
[roles](roles.md).

## One box, many workspaces

By default each workspace gets its own box, so every new project logs
in again and sets everything up again. A role can make its box follow
you:

```toml
[agent]
resume = "anywhere"
```

```sh
cd ~/rust/a && wormhole box --role alphaca  # box: a3f9c1e40b2d (new)
cd ~/rust/b && wormhole box --role alphaca  # box: a3f9c1e40b2d (resumed; last used in /home/me/rust/a)
```

One process per box still holds. If the box is busy in the first
workspace, the second gets another free box, or a new one that then
follows you too.

Only a role can say this. A workspace's own `wormhole.toml` that says
`anywhere` is refused: a cloned repository must not decide how far its
box reaches.

Any role's box can also be shared once, on purpose:

```sh
cd ~/rust/b && wormhole box --id rust
```

`--id` starts the box with the role it was made from, never with the
manifest of the workspace you are in. A different `--role` is refused,
and so is a box made from another workspace's own manifest.

Each workspace keeps its own conversations in the shared home. But the
agent in one project can read what the others left there, and a
poisoned input in one reaches the next. Share boxes only between
projects you would trust with each other, and `reset` a box that has
seen something hostile.

## Stop, rename, reset, remove

- **`stop`** asks the agent to end, and ends it after five seconds.
  Its own `wormhole box` notices and cleans up.
- **`rename <id|name> <new>`** names a box without starting it. Refused
  while the box runs.
- **`reset`** empties the home but keeps the box: same id, name,
  workspaces and role. The next start sets everything up again, and the
  agent logs in again. `--new` gives you a second box; `reset` gives you
  the first one back, empty.
- **`remove`** deletes the box and its home, for good. It takes several
  at once and checks every name first, so a typo at the end refuses the
  whole line.

`reset` and `remove` take the box's lock first, so they can never delete
a home an agent is writing to. A running box is refused, with the
`wormhole stop` to run first. A home whose record cannot be read is still
a box: its folder name carries the id, so `--id` and `remove` still
work.

## What each box keeps

| Per box | Where |
|---|---|
| `$HOME`: history, logins, tools, caches | `~/.local/share/wormhole/homes/<workspace>-<id>/` |
| Its lock, so it cannot start twice | `~/.local/share/wormhole/locks/<workspace>-<id>.lock` |
| Its record: workspaces, role, CLI, name | `~/.local/share/wormhole/records/<workspace>-<id>.toml` |

`<workspace>` is the name of the folder the box was made in, for your
eyes only; wormhole finds boxes by id. The record sits outside the home
because the agent writes the home. The image is shared, and each box
gets a throwaway copy.

## What boxes share: the workspace

Boxes in one workspace edit the same files with no coordination, like
two people would.

- **Uncommitted edits:** the last write wins, silently.
- **The git index:** shared, so one agent's `git commit -a` can sweep in
  the other's half-done files.
- **Build folders:** fine. cargo and gradle take locks, so builds wait
  their turn.

To avoid the sharing, give each box its own tree. A `git worktree`
inside the workspace is the cheapest way:

```sh
git worktree add wt/feature-a
git worktree add wt/feature-b
```

It has to be inside: a worktree's `.git` file points back at the main
repository, and a box sees only its own workspace. Made outside, git in
the box says `not a git repository`. A separate clone works too, when
the trees should share nothing.

## Starting a box that is already running

```
$ wormhole box --id a3f9c1e40b2d
wormhole: box a3f9c1e40b2d is already running (pid 8213)
```

That is refused from any workspace. The lock is held by the kernel while
the box runs, so a killed box frees it at once and the answer is never
stale.

For a second terminal, attach instead:

```sh
wormhole attach a3f9c1e40b2d             # a shell
wormhole attach a3f9c1e40b2d -- git log  # a command
```

The agent stays in the terminal it started in. Start boxes in tmux,
herdr or zellij to reach them from anywhere, a phone included:
[From your phone](remote.md).

## The environment

A variable gets in only when declared: `[env]` in the
[manifest](manifest.md), or `--env`.

```sh
wormhole box --env PGUSER=root        # this value
wormhole box --env GITHUB_TOKEN       # your shell's value
wormhole attach api --env PGUSER=dev  # change it in a running box
```

A bare `--env NAME` takes your shell's value, which keeps secrets out of
your shell history. A bare name with no value anywhere is refused.

A start settles each variable once, in this order: `fixed`, then
`--env`, then your shell, then a kept `ask` answer, then `default`. That
is the box's environment for its life, and `wormhole ps <id>` shows it
with secrets masked.

Each `attach` refreshes it for the new session:

- a value your shell exports wins;
- otherwise the box's value stays;
- `fixed` never moves;
- `--env` on an attach sets one and keeps it for later attaches.

The attach prints what changed. The agent itself keeps the values it
started with: Linux cannot change another process's environment. If the
box's saved environment cannot be read, the attach refuses and tells you
to restart the box. It never falls back to your whole environment.

## The panel

```sh
wormhole
```

Six tabs, and `tab` moves between them:

- **boxes:** every box, most recently used first
- **roles:** what is installed, and whether each can start
- **store:** what `wormhole gc` sees, and what can go
- **secrets:** the names `ask` has kept, never the values
- **ssh:** hosts from `~/.ssh/config` and `ssh.toml`, trust and defaults
- **host:** the checks `wormhole doctor` runs

The store, ssh and host tabs read the disk, spawn helper processes or
probe the host in the background: the panel stays responsive, says
`loading…` while it gathers, and `r` reloads ssh and host.

On every tab, `?` lists the keys, `/` filters, and `:` lists every
command for the row you are on, removal included (it still asks). `q`
quits, and `esc` clears a filter first. Ctrl plus a letter is ignored,
and Ctrl-C backs out like `esc`.

On the boxes tab:

| Key | What it does |
|---|---|
| `enter` | join a running box, or start an idle one |
| `n` | a new box: pick a role and a CLI, then check the preview |
| `d` | stop the running box |
| `N` | rename the box |
| `x` | remove it; asks first |
| `r` | reset it; asks first |
| `y` | the only key that says yes; any other key says no |
| `j` `k`, arrows, `g` `G`, PageUp, PageDown | move |

Under the list are the details of the box under the cursor: its alias,
state, product, role, and every workspace it has worked in. A session
runs in the panel's terminal, and the panel comes back when it ends. If
the session failed, the panel waits for a key so you can read what it
printed.

**Enter on an idle box** asks which workspace to start in. The cursor
starts where a plain start would go, and workspaces that are gone are
not offered. If the box may run in the workspace you are in and never
has, that is offered too, marked `(here, never run in)`. Picking it
shows the whole recipe and asks, because it points the box's home at a
new tree. A box made from a workspace's own `wormhole.toml` only ever
runs there.

**`n`** asks what to start from, this workspace's `wormhole.toml` or an
installed role, then which CLI if there is a choice. Then it shows every
option of the start, ending with the exact command that will run:

```
start a box with:

> recipe                alphaca
  product               grok
  name                  none; the id names it
  login                 what the recipe says
  variable              only what the recipe declares
  instead of the agent  nothing; the agent runs
  start                 wormhole box --new --role alphaca --run grok
```

Enter on a line changes it. Enter on the last line opens the preview,
and Enter there starts the box. A command typed instead of the agent is
split the way a shell splits it.

**The other tabs.** On roles, Enter shows a recipe, `a` installs a role
folder, and `x` uninstalls it (the folder stays). A role pinned to a
commit is installed only with `wormhole role add`, on purpose. On store,
`u` adds what no box uses, and `x` removes what is proven, after asking.
On secrets, `s` keeps one, masked, and `x` forgets one. On ssh, `t`
trusts a host key, `d` toggles whether every box may use it, `a` adds
a custom host, `x` removes one, and `r` reloads. On host, `r` runs
the checks again.

Homes the panel cannot read are listed under `could not read:`. Reach
them with `wormhole box --id <id>` or `wormhole remove <id>`.

## Homes from older versions

They carry over. A home made before boxes had ids is named
`<workspace>-<12 hex>`, and that hex becomes its id. A record from
before roles had an identity is matched on the role typed back then,
and updated at its next start. A record kept inside an old home is read
where it is, and moved out to `records/` at the next start, `rename` or
`reset`.

## Reclaiming

`wormhole gc` deletes only what it can prove.

```sh
wormhole gc                          # report only
wormhole gc --delete                 # remove what is proven dead
wormhole gc --delete --unreferenced  # and what no box here uses
```

When a box is dead:

| Box | Dead when | Otherwise |
|---|---|---|
| made from a workspace's own manifest | that workspace is gone | live |
| of a role with `resume = "here"` | every workspace it ran in is gone | live |
| of a role with `resume = "anywhere"` | never, because of its workspaces | live |
| of a role whose folder is gone | always | |
| of a role that cannot be read | never | live while one of its workspaces exists, then unproven |

A running box is always live, and an idle box is never dead just for
being old. A lock or record whose box is gone or dead goes with it, and
so does a build's lock nobody holds. `gc` holds a box's lock while it
removes the home, record or lock, and a build's lock while it removes a
half-built image, so a start that arrives meanwhile is refused, not
raced.

Images, bases and artifacts are named by digest, and each box's recipe
names the digests it needs. So `gc` can prove what nothing uses:

| Verdict | Means | Taken by |
|---|---|---|
| `dead` | proven finished with | `--delete` |
| `unreferenced` | no box on this machine starts from it | `--delete --unreferenced` |
| `unproven` | a recipe could not be read | nothing |

Each size is what removing that thing alone gives back. A running
box's root is a copy of its image, and on Btrfs and XFS the two share
their blocks: neither row counts them, since removing one frees none.
The total counts such shared data once. Sizes are before compression.

`unreferenced` is weaker than dead: an image you built but never started
a box from looks the same. That is why it needs its own flag. The report
shows how much that flag would free. One unreadable recipe makes the
whole answer `unproven` rather than deleting on a guess. The image of a
running box, and one still being built, is always kept.
