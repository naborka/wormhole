# Boxes

A box is not a process. It is a kept thing with a name: its own `$HOME`,
its own history, its own logins and whatever its preflight hook installed.
Starting it runs it; stopping it puts it down; starting it again picks it
up where it was.

A folder holds as many boxes as you make.

```sh
wormhole box                 # first time here: makes a box
wormhole box                 # later: back to that same box
wormhole box --new           # another box, its own home, beside the first
wormhole ps --all            # every box this host keeps
wormhole box --new --as api      # another box, called `api`
wormhole box --id a3f9c1e40b2d   # that exact box, whenever (or `--id api`)
wormhole stop a3f9c1e40b2d       # end a running box, from anywhere
wormhole rename api web          # call it something else
wormhole reset api               # keep the box, empty its home
wormhole remove api                  # take it away for good
```

Every command that takes a box takes either form: the id `ps` prints, or
the name you gave it. Which one you typed is decided by the string itself.

## Ids

Every box has a twelve-character id, assigned when it is made and fixed
for as long as it exists. It is the one name wormhole uses: `ps` prints
it, `attach` takes it, `--id` takes it. A box can also be given a name to
type instead: see [Names](#names).

```
$ wormhole ps --all
ID            NAME     ALIAS  STATE         ROLE     AGENT   LAST USED  WORKSPACE
a3f9c1e40b2d  Alphaca  api    running 8213  alphaca  claude  2m         /home/me/proj
7d2e04ab91ff  Alphaca  -      idle          alphaca  claude  3h12m      /home/me/proj
c518bb0d7a34  -        -      idle          -        claude  2d1h       /home/me/notes
```

A `+2` on the end of a `WORKSPACE` cell means that box has served two
more. `wormhole ps <id>` names them, and says which are still there:

```
$ wormhole ps a3f9c1e40b2d
ID            NAME     ALIAS  STATE         ROLE     AGENT  LAST USED  WORKSPACE
a3f9c1e40b2d  Alphaca  api    running 8213  alphaca  claude  2m        /home/me/proj +2

workspaces:
  /home/me/proj      (last used)
  /home/me/rust/a
  /home/me/rust/old  (gone)
```

## Names

An id is derived and cannot be chosen. Give a box a name and type that
instead:

```sh
wormhole box --new --as api
wormhole box --new --as web

wormhole attach api
wormhole stop web
wormhole box --id api        # back into it later
```

Everything that takes a box takes both forms: the id `ps` prints, or the
name you gave it. Which one you typed comes from the string itself: twelve
hex characters is always an id, which is why a name may never be twelve hex
characters.

`--as` on a box that already has a name renames it; leaving it off keeps
the name it had. A name names one box on this host, because a box may run
in any workspace and its name has to reach it from each. A name another
box already answers to is refused rather than silently moved. Two boxes
an older wormhole let share a name in two workspaces keep answering to it
where each has run; from anywhere else that name is refused, and both ids
are named.

```
$ wormhole ps --all
ID            NAME     ALIAS  STATE         ROLE     AGENT   LAST USED  WORKSPACE
a3f9c1e40b2d  Alphaca  api    running 8213  alphaca  claude  2m         /home/me/proj
7d2e04ab91ff  Alphaca  web    idle          alphaca  claude  3h12m      /home/me/proj
```

`NAME` is what the manifest calls the box and several boxes share it;
`ALIAS` is the one that names exactly one.

## What a bare `wormhole box` does

It resumes the most recently used box for this role that has run in this
workspace. If every one of them is already running, it makes another. A
role that says `resume = "anywhere"` widens that to its boxes from every
workspace: see [one box, many workspaces](#one-box-many-workspaces).

So typing the same command twice gets you back the same box, and you never
pile up strangers by accident. Making another is something you ask for.
A start that fails part way, on a bad base URL or a failed build, still
leaves the box: the next start resumes it instead of making another.

```sh
$ wormhole box              # box: a3f9c1e40b2d (new)
$ wormhole box              # box: a3f9c1e40b2d (resumed)
$ wormhole box --new        # box: 7d2e04ab91ff (new)
```

The role is part of the match. A `rust` run never resumes a `java` box.
The CLI is too: grok and claude are two boxes.

New box, several CLIs: the start asks which. `--run grok` skips that.
`wormhole box` resumes the last one, whichever CLI it was.

`--role alphaca` and `--role ./roles/alphaca` are one role. Re-pinning a
fetched role keeps the box you were working in. See [roles](roles.md).

## One box, many workspaces

A box is its home: the login, the installed CLI, the skills, MCP servers
and plugins its hook set up, `~/.cargo`. By default each workspace gets
its own, so every new project starts all of that over. A role can say
that its box follows you instead:

```toml
[agent]
resume = "anywhere"
```

```sh
cd ~/rust/a && wormhole box --role alphaca   # box: a3f9c1e40b2d (new)
cd ~/rust/b && wormhole box --role alphaca   # box: a3f9c1e40b2d (resumed; last used in /home/me/rust/a)
```

The box's claim still holds: one process per box. Started in a second
workspace while it runs in the first, a bare start takes another free box
of the role, or makes one, and that one follows you from then on too. So
a role that says `anywhere` keeps as many homes as you run it at once, not
one per project.

Where it looks, in order: boxes of this role that already ran here, most
recent first, then boxes of this role from anywhere else. The line says
which workspace a resumed box last ran in. Only a role can say this; a
workspace's own `wormhole.toml` that says `anywhere` is refused, because
its box is made from that one file and a cloned repository must not decide
how far its own box reaches.

Any role's box can be shared on purpose, whatever the role says, by naming
it in the new workspace:

```sh
cd ~/rust/b && wormhole box --id rust
```

`--id` from anywhere starts the box with the role it was made from, never
with the manifest of the directory you typed it in. A different `--role`
is refused, and so is a box made from another workspace's own manifest:
its recipe is that file, which no other workspace has.

Each workspace keeps its own conversations inside the one home: the
products key transcripts, memory and trust to the workspace path, and the
workspace is mounted at its real path. What a shared box does widen is
reach: the agent in one project can read what the others left in the
home, and an injection in one reaches the next. Share boxes between
projects you would trust with each other, and reset a box that has been
fed something hostile. See [what the box can reach](access.md).

## Stopping one

```sh
wormhole stop <id>
```

Ends the box's PID 1; its own `wormhole box` sees that and cleans up. `d`
in the [panel](#from-the-panel) does the same to the row the cursor is on, and
says so. On a box that is not running it says that instead, rather than
redrawing an unchanged screen.

## Renaming one

```sh
wormhole rename <id|name> <new name>
```

Sets what a box answers to instead of twelve hex characters. `--as` does
the same at start; this does it without starting anything, so a box you
named badly in a hurry is not a box you have to boot to fix.

No two boxes on the host may share a name: one that already answers for
another box is refused, with that box's id in the message. A name may
never be spellable as an id.

Refused while the box is running: the running box's registry entry carries
the name it started under, nothing rewrites that entry in flight, and a
rename that `attach` could not follow would be a rename in name only.

## Resetting one

```sh
wormhole reset <id|name>
```

Empties the box's home and keeps the box. Same id, same name, same
workspaces, same role: nothing the agent put there. The next start seeds
the instructions and the first-run answers again, and the
agent logs in again.

This is the difference between starting over and starting *somewhere
else*. `wormhole box --new` gives you a second box beside the first;
`reset` gives you the first one back, empty.

## Removing one

```sh
wormhole remove <id|name> [<id|name>...]
```

Takes the box away: its home, and with it the history, the logins and
whatever the agent installed. This cannot be
undone, so it is the one thing wormhole never does on its own: `gc`
removes only what it can *prove* is dead, and a box you are simply
finished with is not something anything can prove.

Several at once, because clearing up after a day's work is what the
command is for. Every name is resolved before any box is removed: a typo
at the end of the list refuses the whole line rather than leaving half of
it done.

Removing and resetting both need the box idle, and both ask the kernel
rather than a list: they take the box's own claim first, so neither can
ever delete a home an agent is writing to. A running box is refused, with
the `wormhole stop` line that comes first.

A home whose record cannot be read is still a box here. Its directory name
carries the id, which is why `--id` can start one, so `remove` takes one too.
A box you can see and cannot get rid of is a state this store does not
have.

## What each box keeps to itself

| Per box | Where |
|---|---|
| `$HOME`: history, logins, toolchain, caches | `~/.local/share/wormhole/homes/<workspace>-<id>/` |
| Its claim, so the same box cannot start twice | `~/.local/share/wormhole/locks/<workspace>-<id>.lock` |
| Its record: where it ran, its role, its CLI, its name | `~/.local/share/wormhole/records/<workspace>-<id>.toml` |

`<workspace>` is the basename of the workspace the box was made in, for
you to find it by eye; wormhole finds a box by its id. Two boxes never
share any of these. One shared `$HOME` would be two agents writing one
history, one config and one instructions file at the same time.

The record is beside the claim and not in the home, because the home is
the agent's to write. A record the agent could rewrite would let it pick
which workspace the next start mounts, or which role picks its home up.

The image is shared, because it is read-only in effect: a box gets a
throwaway copy and deletes it on exit.

## What they do share: the workspace

Boxes in one folder edit the same files, with no coordination between
them. That is the point: two agents working the same tree, like two
people would. It is also the cost, and it is worth knowing exactly where
it bites:

- **Uncommitted edits.** Last write wins, silently. Neither agent can see
  that the other overwrote it.
- **The git index.** `.git/index` is shared *when both boxes work the same
  tree*. Past the `index.lock` collisions, one agent's `git commit -a`
  sweeps in the other's half-finished files and commits them. A worktree
  each ends this: see below.
- **Build directories.** `target/`, `build/` and the like are fine: cargo
  and gradle take file locks, so builds queue instead of corrupting each
  other. Slower, not broken.

If you want the parallelism without the sharing, give each box a tree of
its own. A `git worktree` **inside the workspace** is the cheapest way,
and it is what several boxes in one folder are for:

```sh
git worktree add wt/feature-a
git worktree add wt/feature-b

wormhole box --new     # point one box at wt/feature-a
wormhole box --new     # and another at wt/feature-b
```

Each worktree has its own index, its own `HEAD` and its own branch, so
two agents stop sharing `.git/index` entirely, while still sharing one
object store, which a clone would duplicate.

**Where the worktree lives is the whole question.** A worktree's `.git` is
a line of text, `gitdir: /abs/path/to/main/.git/worktrees/<name>`, and
the box sees only the workspace you started it in. Created *inside* the
workspace, that path is inside the mount and every git command works.
Created *outside* it, the path is not there and git answers `fatal: not a
git repository`.

A clone works too, and is what you want when the trees should share
nothing at all:

```sh
git clone git@github.com:you/proj.git ~/work/proj-b
cd ~/work/proj-b && wormhole box
```

## Only starting the same box twice is refused

```
$ wormhole box --id a3f9c1e40b2d
wormhole: box a3f9c1e40b2d is already running (pid 8213)
```

That holds wherever the box is started: a box running in one workspace is
refused by name in another too.

The claim is an `flock`, held by the kernel for the process's whole life.
Nothing has to be reaped: a box killed at any point stops holding it that
instant. Whether a box is free is asked by *taking* its lock, never by
reading a list, so the answer cannot go stale between the reading and the
start.

To get a second terminal into a box that is already running, attach to it
rather than starting it again:

```sh
wormhole attach a3f9c1e40b2d             # a shell in it
wormhole attach a3f9c1e40b2d -- git log  # any command in it
```

The agent stays in the terminal the box was started in. Start boxes in a
tmux, herdr or zellij pane and that terminal can be reached from any other
one, a phone included: [From your phone](remote.md).

## The environment

A variable reaches a box only when it is declared: by `[env]` in the
[manifest](manifest.md), or by `--env` on the command line.

```sh
wormhole box --env PGUSER=root        # this value
wormhole box --env GITHUB_TOKEN       # the value your shell exports
wormhole attach api --env PGUSER=dev  # change it in a running box
```

A bare `--env NAME` carries your shell's value, which keeps a secret out
of the shell history. A bare name that has no value anywhere is refused.

A start settles each variable once, in this order: the manifest's `fixed`
value, then `--env`, then your shell's value, then a kept `ask` answer,
then the manifest's `default`. The result is the box's environment for its
whole life. It is kept beside the running box, readable only by you, and
`wormhole ps <id|name>` prints it with secrets masked.

Every `wormhole attach` refreshes it for the session it opens:

- a value your attaching shell exports wins;
- where your shell exports none, the box's value stays;
- a `fixed` value never moves;
- `--env` on the attach sets or adds one, and the change is kept, so later
  attaches get it too.

The attach prints which variables changed. A refresh reaches new sessions
only: the agent started with the box keeps the values it started with,
because Linux lets no process rewrite another's environment.

A running box whose kept environment cannot be read refuses the attach,
and says to stop the box and start it again. The session never falls back
to your whole shell environment.

## From the panel

```sh
wormhole
```

The panel has five tabs, one per noun this tool has. `tab` moves between
them:

```
[boxes] roles  store  secrets  host
```

- **boxes**: every box, running and idle, most recently used first
- **roles**: what is installed, and whether each can start
- **store**: what the data home holds and what of it can be given back
- **secrets**: the names of values `ask` keeps, never the values
- **host**: the probes `wormhole doctor` runs

Every tab shares four keys. `?` lists that tab's own keys on a screen of
its own, including the ones the hint line has no room for. `/` narrows
the list to what you type next, and while you are typing it every letter
is a letter rather than the key it spells. `:` opens every command this
tool has, bound to the row the cursor is on and showing the exact command
line each one is. A command that removes asks first, as its key does. `q`
leaves; `esc` takes back a filter first. Ctrl with a letter is not that
letter: a chord is ignored, and Ctrl-C leaves the screen that is up, as
`esc` does.

On the boxes tab, enter does the one thing that row allows: join a box
that is running, start one that is not. The session runs on this
terminal, and when it ends the panel is back, with the list as it now
is. A session that failed waits for a key first, so what it printed can
be read before the panel covers it.

| Key | What it does |
|---|---|
| `enter` | join a running box, or ask where to start an idle one |
| `n` | new box: pick a role, then everything a start can be told |
| `d` | stop the running box on this row |
| `N` | name this box, without starting it |
| `x` | remove this box: asks first |
| `r` | reset this box, keeping the box: asks first |
| `y` | the one key that answers a question |
| `q` | quit, or take back a question |

`j`/`k` and the arrows move; `g` and `G` go to the first and last row;
PageUp and PageDown move a screenful. `?` names all of them.

Under the list is everything the table has no column for, about the box
the cursor is on: what it answers to, what it runs, the recipe it was made
from, and every workspace it has served. The table says `+2` at the end of
a row; this is what those two are.

```
  ID            NAME       STATE  AGENT   LAST USED  WORKSPACE
> a4ae69443c54  Alphaca    idle   grok    3d0h       ~/work/checkout +2

alias       -
state       idle
product     grok
role        dir:/home/me/roles/alphaca-java
workspaces
            /home/me/work/checkout  (last used)
            /home/me/rust/a
            /home/me/rust/old  (gone)
```

A workspace marked `(gone)` is one the box served and that is not there
any more. It is shown because it is part of what the box is, and it is
never offered as somewhere to start.

`x` and `r` both take an agent's history, so both ask before they act, and
`y` is the only key that answers. **Every** other key cancels: `q`
included, because `q` is the reflex for "no" and taking the whole panel
down on it would be the one answer nobody meant.

They are the same bodies `wormhole remove` and `wormhole reset` use, so what
`x` does in here and what `remove` does out there can never drift apart.
Neither offers itself on a running box: the row says `d` stops it first.

A key the panel understands but cannot act on where the cursor is says so
under the hints, and the next key clears it. `d` on a box that is not
running is that case: it kills nothing, and it tells you rather than
redrawing a screen that looks unchanged.

### Enter: which folder to start in

A box can have worked in several folders, so starting one is two
questions: which box, and where. Enter on an idle box asks the second:

```
start this box in:

> /home/me/work/checkout  (last used)
  /home/me/rust/a
  /home/me/proj           (here, never run in)

  enter choose   q back
```

The cursor starts on the folder a start that asked nobody would have
taken: the one you are standing in when the box has worked there,
otherwise the one it used last. So agreeing costs one more keystroke than
not being asked, and disagreeing is possible.

A folder that is gone is not offered, because it is not somewhere a box
can start. `wormhole ps <id>` still lists it, marked `(gone)`, because it
is part of what the box is.

The last entry, `(here, never run in)`, appears when the box may run in
the folder you are standing in and never has. Choosing it is the same
thing `wormhole box --id <id>` typed in a new folder does: it points the
box's kept home, with its history and its logins, at this folder, and adds
this folder to the ones it can be resumed in. So it is not done on a
keystroke: the screen says what it means and shows the whole recipe under
it, and Enter is what agrees:

```
box a4ae69443c54 has never run in /home/me/proj.
Starting it here points its kept home — its history, its logins, whatever
it installed — at this tree, and adds this tree to the list it can be
resumed in.

manifest: role alphaca-java
...
enter start   jk scroll   q back
```

A box made from a folder's own `wormhole.toml` is never offered a second
folder. Its recipe is that file, so it runs where that file is, and the
list it is asked about holds one entry.

### `n`: everything a start can be told

`n` asks what the box starts from, this workspace's `wormhole.toml` or an
installed role, then, when that role lists more than one, which CLI. Then
it shows what the start will be, as the command line it is:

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

Enter on a line sets it; enter on the last line goes on to the permission
preview, where enter starts the box. The login cycles
through `none`, `copy` and `share` rather than being typed. What is unset
reads as what leaving it unset means, the same way the permission preview
reads. The last line is the command, and it is the command that runs, so
the screen cannot promise an argument the start would refuse. A command
typed in place of the agent is split as a shell splits it: quotes group
words, and nothing is expanded.

### The other tabs

**roles** lists what is installed. Enter shows a role's whole recipe, the
same screen `wormhole role show` prints. `a` installs a role you wrote,
by the directory it lives in. `x` takes a name back and leaves the
directory alone.

A role pinned to somebody else's commit is still installed with `wormhole
role add <url>@<sha>`. Fetching a stranger's repository and approving the
shell it would run on your machine is the one thing in this tool that has
to be asked for deliberately, so it stays a command you typed.

**store** is `wormhole gc` as a list: every item, what can be proven about
it, and how big it is. `u` widens the count to what no box on this host
references. `x` gives back everything the sweep has proven, asking first.

**secrets** lists the names of what `ask` has kept, never the values. `s`
keeps one, reading it masked. `x` forgets one.

**host** is `wormhole doctor`: every probe and its result, with the detail
of a failure under the list. `r` runs them again.

A home the panel cannot read is named under `could not read:`, on the
panel's own screen: nothing prints over the box list while the panel is
up. Such a home has no row to put a cursor on, so it is reached by id from
the command line: `wormhole box --id <id>` starts it and `wormhole remove
<id>` takes it away, both by its directory rather than by a record neither
can read.

## Upgrading

Homes kept before boxes had ids are adopted, not orphaned: an old home is
already named `<workspace>-<twelve hex>`, and that hex is read as the id
of its workspace's first box. History, logins and installed toolchains
carry over with nothing to do.

The same holds for homes kept before a role had an identity. Such a record
carries only the reference somebody typed at the time, so it is matched on
that, exactly as it used to be; the first start under this wormhole writes
the identity into it and it behaves like any other from then on.

Records an older wormhole kept inside the home are read as they are, and
moved out to `records/` at the box's next start, or at a `rename` or
`reset`. An older wormhole run after that sees such a box as a home that
holds no record: it lists it as a problem, never resumes it by a bare
start, and `gc` keeps it; `--id` and `remove` still find it by its
directory.

## Reclaiming

`wormhole gc` deletes only what it can prove. A box is dead when nothing
can start it again, and its record and its recipe say so together:

| Box | Dead when | Otherwise |
|---|---|---|
| made from a workspace's own manifest | that workspace is gone | live |
| of a role that resumes `here` | every workspace it ran in is gone | live |
| of a role that resumes `anywhere` | never by its workspaces: the next project resumes it | live |
| of a role whose directory is gone | always: no start can resolve its role | |
| of a role that cannot be read | never | live while a workspace it ran in exists, unproven after |

A box that is running is live, whatever its record says. A box kept
however long it has been idle is still kept. A lock file or a
record whose box is gone is dead too: `remove` leaves the lock behind on
purpose, because unlinking a lock while holding it would let another start
take a second, different one for the same box. A build's lock file lives
beside the box locks and is never removed.

`gc` holds a box's claim while it removes that box's home, and a build's
claim while it removes a half-built image. A start that arrives between
the report and the removal is refused instead of raced.

```sh
wormhole gc                            # report only
wormhole gc --delete                   # remove what is proven dead
wormhole gc --delete --unreferenced    # and what no box here starts from
```

### Images, bases and artifacts

Each of these is named by a digest, and a recipe names every digest the
store keeps on its behalf: the image it builds to, the base rootfs it
starts from, and every artifact it pins. So reading the recipe of every
box on this host turns *"nothing records what this belongs to"* into a
proof, and a version bump does not leave a gigabyte behind for good.

Three verdicts, and the difference between them is the whole point:

| Verdict | Means | Taken by |
|---|---|---|
| `dead` | proven finished with | `--delete` |
| `unreferenced` | proven that no box here starts from it | `--delete --unreferenced` |
| `unproven` | a recipe could not be read, so nothing can be proven | nothing |

`unreferenced` is not the same claim as `dead`. A recipe you have built
but never started a box from references nothing that can be counted, so it
reads unreferenced and is correct to keep, which is why a bare `--delete`
leaves it and you have to ask for it by name. The report says how much
more the flag would give back, so the number is never silently missing
from both columns.

One recipe that cannot be read may be the very one that references an
image, so a single unreadable manifest makes the whole answer `unproven`
rather than quietly deleting on a gap in the evidence. The image a
*running* box is using is always kept: with `rootfs = "readonly"` that
image is the box's live root. An image that is still being built is live
while its build runs, and dead once that build is gone.
