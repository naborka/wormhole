# What changed

Written for a person, not a machine. Newest first. `STATUS.md` is the
precise tracker; this is the plain-words version of the same story.

Wormhole runs a coding agent inside a box. The box only sees what you
explicitly hand it. Everything below is about making that sentence more
true.

## Unreleased

### Kilo CLI runs in a box

`run = "kilo"` starts Kilo CLI, and `alphaca` offers it beside claude,
codex and grok: `wormhole box --role alphaca --run kilo`. Inside, Kilo
reads the same instructions every box gets, asks for no permission, and
logs in with `kilo auth login`, which prints a code for your browser.
The `alphaca` hook installs it from Kilo's own release, checked against
the checksums that release publishes, with the same skills and context7
the other products get.

rtk works in it, with one limit Kilo forced. Kilo judges a command after
rtk has rewritten it, and its read-only modes allow `git status` but not
`rtk git status`, so rtk's own plugin made Plan mode refuse its own
allowed commands. The role's plugin rewrites only where no rule of
Kilo's can tell the two apart: in Code mode every command goes through
rtk, in Plan and Ask they run as written.

### Fixed: a start re-sorted an agent's own settings

Every start rewrites the agent's config file to put its answers in, and
it wrote every other key back in alphabetical order. Nobody noticed,
because no agent cared, until Kilo: it reads permission rules in order,
so sorting them changed what it allowed. A start now leaves every key
where the agent put it.

### Fixed: a stalled download could hold a box's start open

The `alphaca` hook gave up on a server that never answered, but not on a
download that started and then stopped, so one stalled mirror kept the
box from ever starting. Every download in the hook now gives up after 30
seconds below 1 KiB a second. Along the way, a codex update that
downloaded but would not run no longer replaces the codex that did.

### Fixed: a read-only root could not start a box

`[runtime] rootfs = "readonly"` bound the image itself as the box's root,
and then had to make a mount point for your home at `/home/<you>` inside
it, which a read-only image cannot take. Every such start failed with
"Read-only file system". The root is now a small in-memory layer with the
image's own directories lent back read-only, one by one: nothing is copied,
nothing is written into the image, and `/usr` still refuses every write.

### Every box from a phone, with tmux as it is

A box runs in the terminal you start it in, and in a tmux window that is
all a phone needs: Moshi, or any SSH app, lists the session, opens the tab
and finds the agent running. Open a new tab, start the panel there, and
Enter runs the box right in that tab; another box wants another tab.
wormhole asks tmux for nothing and needs no setting, on any computer.
Claude and Codex boxes now ring the terminal bell whenever they need you,
so tmux marks their tab and every terminal attached hears it.
`wormhole attach` now opens a shell in the box instead of starting a second
agent beside the first: the agent stays in its own tab. The handbook's new
"From your phone" page has the rest, including which tmux defaults to keep
and why moshi-hook and Tailscale SSH must stay off a wormhole host: every
box can reach both.

### Fixed: a login shell lost the box's `PATH`

Codex runs every command and hook through `sh -lc`, and Alpine's
`/etc/profile` opens by setting `PATH` to the image's directories. So
`rtk`, `codex` and whatever else the preflight put in `~/.local/bin`
answered "not found" from every hook and every rewritten command, while
the same binaries ran fine by absolute path. The box now writes its own
`PATH` into `/etc/profile.d/00-wormhole.sh` at every start, which
`/etc/profile` sources after its own line, so a login shell ends where
the exec began.

### Codex may `rm`

Codex forbids `rm -f` outright under `approval_policy = "never"`: with
prompts off it cannot ask, so it refuses, and the bypass flag does not
reach that check. In a box the workspace is the only thing that
survives, version control is the undo point, and the box is what holds
the line, so every codex start now writes `~/.codex/rules/wormhole.rules`
allowing `rm`.

### The `alphaca` box carries more of what a task needs

Measured against one day's work in it: `pnpm` (JavaScript build; a
repository's `packageManager` pin switches to that version's JavaScript
build, never the native one, which has no musl binary), `python3` for
the skills that ship scripts, PostgreSQL 17 with pgvector for a
disposable test database, `tzdata` so a time zone name resolves, GNU
`tar`. rtk's display emoji are turned off, as the box's writing rule
asks. Playwright's browsers stay out, Alpine cannot run them; the box
instead takes `PW_TEST_CONNECT_WS_ENDPOINT` from the host, so a host-side
`npx playwright run-server` serves the suite. `rules/box.md` says how
each is used. `tar` and `tzdata` join every Alpine recipe shipped here,
and a test keeps them there.

### Fixed: a codex box died at its first start

Codex now starts a background app-server on every run, and records the
process it spawned by asking `ps -p <pid> -o stat= -o lstart=`. Alpine's
`ps` is a BusyBox applet that knows neither `-p` nor `lstart`, so the
question failed and codex exited with "failed to read start time for
pid-managed app server" before the agent ever appeared. The `alphaca`
role now installs `procps-ng`, whose `ps` answers, and a test keeps it in
every Alpine recipe that can run codex. Same class as the `grep` fix
below: a BusyBox applet refusing the flags a program writes.

### The panel comes back

Enter used to exec into the box: the panel was a launcher that exited,
and when the agent ended you had a shell prompt and typed `wormhole`
again. Now the session runs as a child on the same terminal and the panel
is drawn again when it ends, with the list as it now is. A session that
failed waits for a key first, so its message is read before the panel
covers it. Ctrl-C still belongs to the session: the panel waiting behind
it ignores the signal while it waits, and takes its handlers back after.

### Fixed: the box's `grep` was BusyBox, and it refused the agent

Alpine's `grep`, `find`, `sed`, `diff` and `tree` are BusyBox applets,
and BusyBox refuses the GNU flags every agent writes. Worse, the rtk hook
that compacts Claude's command output passes `--null` to whatever `grep`
is on the path, so in the shipped image every plain `grep` from Claude
failed with a usage message, and `rtk tree` printed its own options back
as errors. Run directly, BusyBox grep took four and a half minutes over
this repository where GNU grep took nine seconds and ripgrep well under
one — longer than the agent waits, so it looked like a hang.

Every Alpine recipe this repository ships — the workspace's own, the
`alphaca` role, and the starter `wormhole init` writes — now installs the
GNU `grep`, `findutils`, `sed`, `coreutils`, `diffutils`, `gawk` and
`tree`, three megabytes together, and a test keeps it so. The default
instructions no longer send the agent to `ncdu` and `btop`, which are
full-screen programs that never return in a pipe; a second test keeps
that table free of programs that need a person.

### Fixed: a codex box got nothing from rtk

rtk is what keeps command output short for the agent. For codex it did
nothing: its codex hook answers no rewrite for the payload codex sends,
and the instructions line it appended went through wormhole's
`.codex/AGENTS.md` symlink into the canonical file, which the next start
rewrites. The alphaca hook now writes codex's `hooks.json` itself, pointing
at the rtk processor that does answer, and the role's own instructions
carry the text rtk used to append. The guide says why: pointer files are
rewritten every start. Measurements in `docs/research/box-tools-jvm.md`.

### The alphaca box builds and tests faster, and says less

Measured inside the box, on this repository: linking with `mold` takes a
rebuild after an edit from 2.3 s to 1.0 s; `cargo nextest` runs the suite
in 1.8 s instead of 2.4 s and, with two environment variables the role now
fixes, reports 595 tests in 510 bytes instead of 44 KB. `ast-grep` answers
"any `.unwrap()` outside tests?" with the exact number where ripgrep hands
back 25 lines to read. `jq`, `hyperfine`, `shellcheck` and `typos` join
them; the last two found a one-item loop in the role's own hook and two
misspelled test names, both fixed. The measurements and the verdict on
every other tool from the usual lists are in `docs/research/box-tools.md`.

### Enter asks which folder, instead of guessing

A box remembers every folder it has worked in, and Enter picked one for
you: the folder you were standing in if the box had worked there,
otherwise the one it used last. That guess was right often enough to be
invisible, and when it was wrong there was no way to say so — which was
the original complaint, and `w` only answered it for people who had found
`w`.

Enter on an idle box now asks. The list is the folders that box can
actually be started in, each marked: the one it used last, the one you are
standing in, and — when the box may run here and never has — the one you
are standing in as somewhere new. The cursor starts on the folder the old
guess would have taken, so agreeing costs one more keystroke than not
being asked at all, and disagreeing is possible, which it was not before.

Choosing the new folder still shows what it means and the whole recipe
under it before anything starts: pointing a box's kept home at a tree it
has never seen is what `wormhole box --id X` typed there already did, and
it should not happen on a reflex.

`w` is gone. It did exactly what Enter now does, and a second key for one
thing is a key that can start meaning something else.
### The panel reaches the whole tool, not just boxes

The panel listed boxes and did six things to them. Roles, the store, the
kept secrets and the host check had no screen at all, and a start from it
could not say what to call the box, which login to use, which variable to
carry or what to run instead of the agent. Those were command-line-only,
which meant quitting the panel to do most of what this tool does.

It now has five tabs, one per noun the tool has, and `tab` moves between
them: boxes, roles, store, secrets, host. Roles lists what is installed
and shows any role's whole recipe; `a` installs one you wrote and `x`
takes a name back. The store is `wormhole gc` as a list you can look
through before giving anything back. Secrets lists the names of what has
been kept, never the values, and keeps or forgets one. Host is the doctor
check, re-run on a key.

Installing a role pinned to somebody else's commit is still a typed
command. Fetching a stranger's repository and approving the shell it
would run on this machine is the one thing here that should not happen on
a keystroke.

### Every key is on a screen, and every command is on a list

`?` puts the keys of whatever screen you are on onto a screen of its own,
including the ones the hint line has no room to name. The hints and the
help and the decoder now read one table, so a key that works and is not
listed cannot exist, and a keycap on the screen that does nothing cannot
either.

`:` opens every command this tool has, bound to the row the cursor is on
and showing the exact command line each one is. Choosing one does the
same thing the key for it does — they are one body, so the list cannot
drift from the keys. A test reads the tool's own command dispatch and
fails if anything it answers to is missing from that list.

### The list can be narrowed, and moved through

`/` narrows the list to what you type. While you are typing it, every
letter is a letter rather than the key it spells, which is what lets you
search for `qw` on a screen where `q` leaves and `w` picks a folder. The
screen says what it is hiding and how much. `esc` takes the filter back
before it takes the panel.

`g` and `G` go to the first and last row, PageUp and PageDown move a
screenful, and Home and End are the same two keys under other names.

### A start from the panel can say everything a start can say

`n` now shows what the start will be, as the command line it is: the
recipe, the product, a name, the login, a variable, a command instead of
the agent. Enter on a line sets it, enter on the last line starts. What
is unset reads as what leaving it unset means. The line on the screen is
the line that runs, and a test parses it back with the same parser
`wormhole box` uses, so the screen cannot offer an argument the start
would refuse.

### Naming a box no longer needs the command line

`N` on a box asks for a name and sets it. A name another box already
answers to is refused with the reason, and what you typed stays on the
screen to be edited — retyping a whole name because one character was
taken is the kind of friction that sends people back to the shell.

### The panel says which folders a box has worked in, and lets you pick one

A box remembers every folder it has run in. Until now the only sign of
that was a `+2` on the end of a line, and there was no way to see what
those two were or to go back to one. The panel picked for you: the folder
you were standing in if the box had run there, otherwise the most recent
one still on disk. Going back to a particular folder meant quitting the
panel, `cd`-ing there and retyping the box's id.

Now the panel has a pane under the list showing everything about the box
the cursor is on, including every folder it has served and whether each is
still there. `w` opens a list of them and starts the box in the one you
pick. `wormhole ps <id>` prints the same list, so a script can have it too.

`w` also offers the folder you are standing in, when the box has never
worked there and is allowed to. Choosing it is the same thing `wormhole
box --id <id>` typed in a new folder already did — it points that box's
kept home, with its history and its logins, at this folder — so it is not
done on a keystroke: the screen says what it means, shows the whole recipe
under it, and Enter is what agrees. A box made from a folder's own
`wormhole.toml` is never offered a second folder, because its recipe is
that file.

### The panel fits the terminal it is drawn on

The box table is eight columns wide and a folder path has no length limit,
so on an ordinary eighty-column terminal every row wrapped and the cursor
marked half of one. The panel never knew how big the terminal was: it
built one long string and wrote it. A list longer than the screen ran off
the bottom, taking the key hints with it, and moving the cursor down moved
it out of sight. Resizing the window did nothing at all — the panel kept
whatever the old size had left on the screen until something else changed.

The panel now measures the terminal and draws for it. Columns that do not
fit are dropped rather than squeezed, emptiest first, and the folder path
keeps its end rather than its beginning. A long list scrolls and says
which part of it you are looking at. A resize redraws. And the permission
preview that a role from someone else is approved on — forty-odd lines,
of which the last ones are the commands that will actually run — scrolls
now, instead of being drawn past the bottom edge where nobody could read
it.

### The cursor follows the box, not the row

The list is sorted by which box ran most recently and it is re-read once a
second, so a box started in another terminal could re-sort the list under
your cursor. `d` does not ask before it stops a box. Between one blink and
the next, the row you were pointing at could be a different box. The
cursor now holds on to the box itself.

### The alphaca box carries fewer skills, and the same ones every time

The hook installed every skill in three repositories — 59 of them, to use
about twenty. Whatever a third party added last week arrived at the next
start, unread. And every installed skill's description sits in the
model's prompt for the whole session, called or not.

The hook now names the skills it wants and pins each repository to a
commit, and it owns the home's set: anything it does not name is removed
on the next start. Twenty-one skills instead of fifty-nine, and a session
starts about 900 tokens lighter.

The `rust-skills` repository went with them. Its single file costs about
9,500 tokens the moment it is invoked, over ground the role's own
`rules/rust.md` mostly covered already. That file grew instead, by what
it was missing — numbers, async, memory, concurrency — and still costs
about 1,400.

### Fixed: codex could not use code mode

Codex is no longer one program. It starts a second one,
`codex-code-mode-host`, from the folder its own binary sits in. The hook
installed only the first, so code mode failed part-way through a task
with "host executable was not found" — and a box already on the newest
codex never repaired itself, because the version it reported looked
right.

The hook now installs the whole package OpenAI publishes, the same one
their own installer uses, into `~/.local/codex`, and points
`~/.local/bin/codex` at it. Whatever helper codex adds next arrives with
it. That costs about 30 MB more than the bare binary.

### One role, not three

`alphaca-codex` and `alphaca-grok` are gone. They were copies of
`alphaca` from before one role could offer three CLIs, and `wormhole box
--role alphaca --run codex` has done their job since. A box still
recorded against either name keeps its home, but can no longer be
resumed by that name.

### One box for every project

A role can keep one box for all your projects instead of one per project.
With `resume = "anywhere"` under the role's `[agent]`, a bare `wormhole
box --role <it>` in any folder resumes that role's last free box, so the
login, the CLI and everything the hook installed are made once. `alphaca`
says it. The start line says where the box last ran. Any role's box can
also be brought into a new folder by hand with `wormhole box --id <it>`.
A box made from a folder's own `wormhole.toml` still runs only in that
folder. The price is reach: one home holds every project's history, so
share a box only between projects you would trust with each other.

The alphaca hook now sets up skills, MCP and plugins once per box, and
again only when that part of the hook changes. Before, every start fetched all three
skill repositories again, about three seconds each.

### Rules the agent reads only when needed

A role can ship rule files beside its persona instead of inside it.
`rules = "rules"` under `[agent]` names a directory; every file in it is
copied to `~/rules/` in the box home on every start. Nothing reads them at
start. The persona says which file to read when, so a box spends context
on, say, Rust rules only when Rust work comes up. `alphaca` does this: its
Rust section moved from `ROLE.md` to `rules/rust.md`.

### Fixed: a box's record lived where the agent could rewrite it

Which folder a box ran in and which role it was sat in its home, which the
agent writes. Enter on that box in the panel started it in whatever folder
the file named, and a rewritten role let another role's start pick its
home up. The record now lives beside the box's lock, out of the agent's
reach, and an older record is moved out at the box's next start.

### Fixed: `--id` could start a role box as something else

Typed in a folder holding its own `wormhole.toml`, `wormhole box --id`
started a role box from that file and recorded it as the box's recipe, so
the box forgot its role. It now starts from the role it records and
refuses a different `--role`.

### Fixed: `gc --delete` could remove the lock of a build in progress

A build's lock sits beside the box locks, and `gc` judged it as the lock
of a box that no longer exists. Two builds of one image could then write
into each other. `gc` never takes a build's lock now.

### Fixed: the alphaca preflight installed no skills

The hook passed wormhole's product name straight to the `skills`
installer as the agent to install for. The installer calls Claude Code
`claude-code`, not `claude`, so every claude box printed "Invalid agents:
claude" and started with no skills. The hook now maps the product to the
installer's name. It also installs globally: without `-g` the installer
writes into the current directory, which in a box is your workspace, so
a working install would have dropped `.claude/skills` and
`.agents/skills` into your project. The codex and grok hooks had the
same scope bug and get the same `-g`. Skills now live in the kept home,
so they survive between boxes.

### A seccomp filter closes the box's one open escalation path

The box drops every capability, but a *new* user namespace starts with a
full set again — so an agent that ran `unshare(CLONE_NEWUSER)` got its
capabilities straight back and reached `mount`, overlayfs and the rest of
the admin-only kernel. The box now carries a seccomp filter that denies
the syscalls that make a namespace (`unshare`, `setns`, `clone` with a
namespace flag, `clone3`) and the ones with the worst container-escape
record (`io_uring`, the kernel keyring, BPF, `kexec`, module loading).
Each returns "not supported", so an ordinary tool that probes for one
does without it while the box keeps `fork`, threads and everything a
build needs. `CONCEPT.md` had promised this filter all along; now it is
real, and proven from inside a running box.

### Fixed: `doctor` said "cannot run wormhole" on hosts that run it fine

`wormhole doctor` failed the whole host — exit 1, "this host cannot run
wormhole" — when `/etc/subuid` had no range or the cgroup hierarchy was
not delegated. Neither stops a box: wormhole maps only your own uid (no
range needed) and a box with no `[limits]` needs no cgroup delegation.
Both are now informational, with a line saying what each is actually for,
so the verdict is `ok` exactly when a box will start. Overlayfs and
Landlock, which the boundary does not use or does not yet apply, moved to
informational for the same reason. Only the two things a box truly needs —
unprivileged user namespaces, and a non-zero limit on them — still fail
the host.

### Fixed: an attach session was a weaker box than the one it joined

`wormhole attach` opens a second terminal into a running box — usually
onto the agent itself. It dropped that session in with a full capability
set, no `no_new_privs`, and no seccomp filter, so the second way into the
box was weaker than the first. Now one path narrows both: the capability
drop, `no_new_privs` and the filter apply to every session.

### Fixed: closing the terminal left the agent running over your files

Killing the `wormhole` that launched a box — closing the terminal, an OOM
kill — left the agent running, detached, over the live workspace. Worse,
the `flock` that means "one process per box" dies with the launcher, so a
second `wormhole box` would open the same home behind the orphan: two
agents writing one history. The box's process is now tied to its
launcher's life, so it goes down when the launcher does.

### Fixed: `--as` names and role identity were filed the wrong way round

A start wrote its box name where the role's identity belongs, and the
identity where the name belongs. So `wormhole box --new --as api` gave a
box that `ps --all` showed with no name, that `box --id api` could not
find, and that a bare `wormhole box` no longer resumed: it made a new
box instead. A role box without `--as` showed `dir:/path/to/role` as its
name, and its role was matched by spelling again.

The record is now built with named fields, so the two cannot swap. A
record the old version wrote is read back the right way round — an
identity always starts `dir:` or `repo:` and a name holds no `:` — so
every box it misfiled answers to its name and resumes again.

### Changed: a multi-product role asks which CLI

A list in `[agent] run` used to start the first name. A terminal now
picks. `--run` names one. Off a terminal, a new box needs `--run`. A
kept box resumes the CLI it already runs.

### Fixed: a shared login an agent could never save

`credentials = "share"` binds your credential file into the box. A bind
is a mount point, and nothing can rename over a mount point — so an
agent that saves a login by writing a new file and moving it into place
got `Resource busy (os error 16)` from its own save, after the whole
login, with nothing in the box explaining why. Grok is such an agent.

Each agent now says how it writes a login, and a `share` that cannot
work is refused before the box starts, naming `copy` and `none`. Codex
writes its `auth.json` in place — checked by saving one through a bind
mount — so sharing still does what it says there. The `alphaca-grok`
role takes `none`: `grok login --device-auth` prints a URL and a code,
which is what a box with no browser needs.

### A third agent: grok

`run = "grok"` launches xAI's Grok Build CLI. Grok has two gates, and a
box answers both: approvals, and the folder trust that decides whether a
headless start reads the workspace's instructions at all. Its own
sandbox is off by default, so there was nothing there to turn off.

Adding it was one entry in the agent table, which is what that table was
built for. One thing the table could not say yet: grok asks nothing a
start could answer for it — its trust comes from a flag and its model
from `GROK_DEFAULT_MODEL` — so "which config file a start seeds" is now
allowed to be *none*, instead of every agent having to name one.

Grok reads no instructions file at the box home root. What it reads
whatever directory it starts in is `~/.grok/rules/`, so the pointer to
the canonical `AGENTS.md` goes there, as a symlink. That is the first
pointer two directories deep, and it moved the "how far back is the home
root" arithmetic out of the file-writing code into the pure core, where
a test can reach it. Two more per-agent facts went with it: the path an
agent reads its instructions from now comes back with the pointer, from
one lookup, and each config seeding names its own file.

A new `alphaca-grok` role carries the whole alphaca kit under grok: the
Rust toolchain, `gh`, rtk as a rules file (grok has no rewrite hook),
the caveman, mattpocock and rust skills in grok's own skills directory,
and context7 as an MCP server in `~/.grok/config.toml`.

### Fixed: a failed Claude Code install looked like one that worked

The alphaca role's preflight installs Claude Code with `curl | bash`. A
`curl` that fails there feeds bash an empty script, which exits 0 — so
the hook announced an install that had not happened, and the box then
started with no agent to run. The binary being on `PATH` is what says
it now.

### Changed: the codex role installs codex and rtk the way alphaca does

The `alphaca-codex` role no longer bakes codex and rtk into its image —
its codex artifact carried a placeholder digest, so the image could not
be built at all. Its preflight hook now keeps the latest release of both
in the box home's `~/.local/bin`, exactly as the alphaca role does for
Claude Code.

### Changed: one box table, and `ps <id>` shows one box

`wormhole ps`, `ps --all` and the panel draw one table — id, name,
alias, state, role, agent, last used, workspace — where `ps` used to
have columns of its own. A running box whose home record cannot be read
is still listed, from the registry that says it runs.

`wormhole env <id>` is now `wormhole ps <id|name>`: that box's row and,
while it runs, the environment it runs under. One command fewer to
learn. `wormhole tui` is gone too; bare `wormhole` was always the panel.

### Changed: a start prints only what differs from the baseline

The last line of a start used to read `boundary: namespaces (host
kernel SHARED) · egress: … · workspace: rw · grants: 0` on every box.
There is one boundary stage, so it no longer names one; the line now
says what the box got beyond the baseline — `dns: 1.1.1.1 · root:
readonly · grants: 2` — and is absent when it got nothing. The
`manifest:` and `root:` lines went the same way: printed only for a
role and for a read-only root.

### Removed: `[runtime] snapshot`, `[env] required` and `secret`, the MicroVM stage

`snapshot = true` took a reflink copy of the workspace and printed what
changed on exit. Off by default and used by no manifest; version control
is the undo point. A `snapshots/` directory left under
`~/.local/share/wormhole` by an earlier version can be deleted.

`required = true` and `secret = true` on an `[env]` variable were used by
no manifest either. `ask = true` already implied a secret, and still
does; a manifest still naming either key is refused by name.

`wormhole doctor` no longer probes for `/dev/kvm`: no MicroVM boundary
exists to be ready for. Eight probes, not nine.

`wormhole run` — the boundary on its own, no manifest — is internal now.
Its eight flags existed for wormhole's own re-exec into the box, and
`wormhole box -- sh` is the way to poke at a boundary.

### Changed: the box's PATH starts with its own `~/.local/bin`

A tool the agent installs into its kept home is found before the
image's copy. The alphaca role uses it: Claude Code and rtk are no
longer baked into the image at a pinned version but installed into the
home by the preflight hook — latest on a box's first start, updated on
every later one — so an update sticks instead of dying with the root.

### Removed: the broker, and every rule that hung off it

The box is on the host's network now and speaks to the model API for
itself. Gone with the broker: the in-box forwarder, `[access] egress`,
`[access] network`, `[access] broker`, `wormhole allow` and `deny`,
`wormhole usage`, and the status line wormhole used to seed so a box
without a credential could still show your usage windows.

Two things drove it. The broker's shape — a proxy the agent was pointed
at — broke real client behaviour more than once: the forwarder served
one connection at a time, and a Claude Code that parks a `CONNECT`
tunnel at startup then never got its prompt through, with nothing
logged and nothing failing but a spinner; and the endpoints the broker
could not inject into (bootstrap, `/usage`, the MCP registry) answered
`401` to the dummy key, quietly turning features off. And an agent that
is meant to be autonomous should not need a host-side process holding
its hand on every request.

What replaces it is a decision you make, not a proxy:

```toml
[access]
credentials = "none"      # or "copy", "share"
```

`none` starts a clean box home and the agent's own `/login` inside the
box does the rest. `copy` seeds your login files into the box home once;
the box refreshes its own copy and your host file is never written.
`share` binds your login file read-write at the same place in the box
home, so one login serves both. `wormhole box --credentials MODE` picks
one for a single start. The banner counts a shared login as the grant it
is.

`dns` now serves the running box as well as the build; leave it out and
the box reads the host's own `/etc/resolv.conf`. `host_ca` is unchanged
and matters more, since everything the box reaches is its own TLS now.

Said plainly: the box can dial anything the host can, and holds whatever
login you gave it. What still holds is the filesystem line — the
workspace, granted paths, its own home, nothing else of the machine —
and the box checks that itself before the agent starts.

Two fixes made on the way — the forwarder taking one thread per
connection, the broker renewing the token the way Claude Code does —
went out with the code they fixed.

A manifest that still says `network`, `broker` or `egress` is refused by
name, with `credentials` as the pointer, rather than with serde's
"unknown field". A host with no `/etc/resolv.conf` and no `dns` line is
refused too, not quietly given no resolver.

### Changed: the terminal is declared for you

`TERM`, `COLORTERM`, `TERM_PROGRAM` and `TERM_PROGRAM_VERSION` are
built-in `[env]` defaults now — wormhole already carried your terminal's
description into the box, so it names the fallback too. Every shipped
manifest lost the same twelve lines, and a manifest that declares one of
the four still wins. The manifests and the role files also lost most of
their comments: what is left says what the code cannot.

### A second agent: codex

`run = "codex"` now launches OpenAI's Codex CLI, with its approvals and
sandbox bypassed the same way claude's prompts are — the box holds the
line, not the prompt. Everything agent-specific moved into one registry
table, so a call site can no longer ask "is this claude?"; it asks the
table what this agent needs. Adding an agent is one table entry.

What follows from that:

- The composed instructions now live once, in `AGENTS.md` at the box
  home root. Each agent's own path gets a pointer to it —
  `.claude/CLAUDE.md` holds an import line, `.codex/AGENTS.md` is a
  symlink, because codex has no import syntax.
- `model` is handed the way each agent reads one: `ANTHROPIC_MODEL` in
  the environment for claude, the `model` key in `.codex/config.toml`
  for codex. Before this, every agent got `ANTHROPIC_MODEL` whether it
  read the variable or not.
- The broker's credential-injection leg is now named for what it always
  was: the Anthropic adapter. Only claude is pointed at it. Codex
  reaches its API through the `CONNECT` tunnel with its own credential
  file, which you grant like any other path.
- The usage feed and its status line read an Anthropic endpoint with the
  host's claude credential, so they now run only for a claude box.
  Before this, the feed thread started for every box, agent or not.

A new `alphaca-codex` role in the repository carries the whole alphaca
kit under codex: the Rust toolchain, `gh`, rtk (`rtk init -g --codex` —
a rules file, since codex has no rewrite hook), and the caveman,
mattpocock and rust skills installed into codex's own skills directory,
with context7 as an MCP server in its config. The codex artifact digest
must be pinned on the host before the first build.

### Fixed: the build box lost its network

Making "no route" the default also took the route away from the build
box, so every `apk add` and `rustup` fetch failed with `temporary error`
and the build stopped at exit 14. The build has no broker to ride — it
fetches for itself, on the host's network, resolving through `[access]
dns` — and now says so explicitly instead of inheriting a default that
was written for the running box.

### The safe way is now the default way

A manifest that says nothing about access gets the design's whole
promise: no route off the machine, and the model API reached through
the host-side broker, so no credential of yours is ever inside the box.
Wormhole starts that broker for you — one per box, with that box's own
allowlist — and stops it with the box. Nothing to run by hand any more.
`network = "host"` remains as the explicit opt-out.

### The box can reach the hosts you name, and only those

New manifest key: `[access] egress = ["crates.io", "*.crates.io"]`.
Every tool that honors `HTTPS_PROXY` — cargo, git, curl, the agent's
own web fetches — reaches those hosts through the broker's CONNECT
tunnel, resolved and dialed on the host, with nothing intercepted. A
host you did not name gets a clear 403 that says exactly how to allow
it. The baseline is empty on purpose.

### `wormhole allow` — unblock a host without restarting anything

When the agent hits a blocked host, the refusal names the fix:
`wormhole allow <box> <host>`. Typed on the host, it takes effect on
the agent's very next attempt — the box, the agent and the broker all
keep running. `wormhole deny` takes a host back the same way. The box
remembers your additions across restarts; your manifest is never
edited behind your back, and nothing inside a box can widen its own
list.

### Secrets are asked for once, ever

New env kind: `[env.CONTEXT7_API_KEY] ask = true`. The first start that
finds it empty asks on the terminal (typed masked, stored host-side in
`~/.config/wormhole/secrets.toml`, mode 0600) and every later box of
every role that declares the same name just has it. One key, typed one
time, serves all your roles. `wormhole secret list | set | remove`
manages the store; values never appear in shell history or on any
screen. Credentials never belong in preflight scripts — those are for
plugins and tools, and the docs now say so.

### Installing from git works on a plain toolchain again

`cargo install` no longer demands the musl target. Where it is missing,
the in-box forwarder is built against the host's own libc, statically,
and the build refuses to embed anything that would need a loader from
somebody's image — so the fix cannot silently undo the guarantee it
bends.

### A brokered reply no longer claims to be HTTP/2

The broker's upstream leg speaks whatever the API negotiates — HTTP/2 —
and the reply's status line said so, verbatim: `HTTP/2 400`. The box's
client speaks HTTP/1.1 on its side and refuses a version its connection
never negotiated. The broker now rewrites just the version token of the
status line to `HTTP/1.1` before anything streams; status, reason and
every following byte move untouched.

### The broker's in-box forwarder now runs in any image

A brokered box used to run wormhole's own binary inside the image, as the
forwarder. Built against the host's glibc, that binary could not start in
a musl image (Alpine), so wormhole refused up front and told you to
rebuild it static. That whole trade is gone: the forwarder is now its own
tiny helper, compiled static against musl and carried inside wormhole's
binary, written into the box at start. It runs under any libc, wormhole
itself can be built however your host likes, and there is still nothing
to install. Building wormhole now needs the musl target
(`rustup target add x86_64-unknown-linux-musl`); the build says exactly
that if it is missing.

### A box's environment is now visible, updatable, and honest on attach

Starting a box with variables in front of the command looked like it
worked, then a later `attach` quietly ran without them: attach used to
carry the attacher's whole shell environment instead of the box's own.
Now the environment a start computes is written down as the box's baked
env, and every attach session gets exactly that — refreshed from your
shell, so exporting a rotated token before attaching is enough. Your
exported value wins, the box's own survives, `fixed` never moves.

New on the command line: `--env NAME[=VALUE]` on `box` and `attach`
declares or updates a variable (bare `NAME` carries the host's value, so
a secret stays out of shell history), and `wormhole env <id>` shows every
variable with its value, source and refresh rule. Every start prints one
line counting what is set and unset; an attach prints only what changed.

New in the manifest: `[env.NAME]` takes `required = true` — the box
refuses to start until the variable has a value, naming the fix — and
`secret = true`, which masks the value on every screen wormhole prints.

An attach no longer leaks the attacher's whole environment into the box:
a session's environment is the baked env and nothing else, the same
whitelist discipline a start already had.

### `wormhole help` is the whole tool on one page

There was no help. A wrong command printed one unbroken line naming every
command and flag wormhole has — the worst of both, too long to scan and too
short to explain anything. Nothing said what a box was, what went in
`wormhole.toml`, how to make a role, or how to move the agent's version.

`wormhole help` (or `--help`, or `-h`) now answers all of that in under 140
lines and 80 columns: the commands grouped by what you are trying to do, a
commented manifest, the four files a role is made of, and the update flow
end to end. Short on purpose — it is written to be read in full, by a person
who has never seen the tool and by an agent with one screenful to spare.

A refusal no longer prints the wall. It prints the usage line for the exact
command you got wrong, then one line saying where the rest is:

```
$ wormhole remove
usage: wormhole remove <id|name> [<id|name>...]
run `wormhole help` for the whole tool on one page
```

The command list has one home, and a test reads the binary's own dispatch
and fails if a command is missing from the page — or on the page and
answered by nothing. It caught one the moment it was written: `wormhole tui`
had been dispatched and undocumented since the panel shipped. A help page
that has drifted is worse than none, because it is believed.

### A box can be renamed, emptied, or taken away

Wormhole could make a box and stop one. It could not get rid of one. A
folder that had collected six boxes over a week stayed at six forever, and
the only way out was `rm -rf` on a directory under
`~/.local/share/wormhole/` that you had to work out the name of yourself.

Three commands close that:

```sh
wormhole rename api web    # call it something else, without starting it
wormhole reset api         # keep the box, throw away what is in it
wormhole remove api web    # take them away for good
```

`remove`, not `rm`: `wormhole role remove` already spells it that way, and
a CLI whose verb changes with its noun is the thing consistency is for.

`rename` sets the name you type instead of twelve hex characters. `--as`
already did that at start; this does it without starting anything, so a
box you named badly in a hurry is not a box you have to boot to fix.

`reset` is the one that is easy to miss. It empties the home and keeps the
*box* — same id, same name, same workspace, same role. That is the
difference between starting over and starting somewhere else: `--new`
gives you a second box beside the first, `reset` gives you the first one
back, empty.

`remove` takes the home and the snapshot beside it. Several at once, because
clearing up after a day's work is what it is for, and every name is
resolved before any box goes — a typo at the end of the line refuses the
whole line rather than leaving half of it done.

All three need the box idle, and none of them asks a list. They take the
box's own claim first, the same lock a start takes, so the kernel is what
answers "is this running" and no removal can ever delete a home an agent
is writing to. A running box is refused, with the `wormhole stop` line
that comes first.

A home whose record cannot be read is still a box here. Its directory name
carries the id — which is why `--id` could always start one — so `remove` now
takes one too. A box you can see and cannot get rid of was the one state
this store should never have had.

### The panel can do all of it too

`x` removes the box the cursor is on, `r` resets it. Both ask first, and
`y` is the only key that answers; every other key cancels, `q` included,
because `q` is the reflex for "no" and taking the whole panel down on it
would be the one answer nobody meant.

They call the same bodies the commands do, so what `x` does in the panel
and what `wormhole remove` does outside it cannot drift apart.

### `wormhole gc` can finally prove an image is unreferenced

Every time you bumped a pinned version, the old image stayed on disk — a
gigabyte at a time — and nothing could ever say it was safe to take.
Wormhole deletes only what it can prove, and nothing recorded what
referenced an image.

Something does now, and it was already there. An image, a base rootfs and
a fetched artifact are each named by a digest, and a recipe names every
digest the store keeps for it. So reading the recipe of every box on this
host is a proof, not a guess:

```sh
wormhole gc                            # report only
wormhole gc --delete                   # remove what is proven dead
wormhole gc --delete --unreferenced    # and what no box here starts from
```

The two flags are two different claims, and keeping them apart is the
point. *Dead* means finished with. *Unreferenced* means no box on this
host starts from it — weaker, because a recipe you have built but never
run a box from references nothing that can be counted. So a bare
`--delete` leaves those, and the report says how much more the second flag
would give back, rather than letting a gigabyte go missing from both
columns.

One recipe that cannot be read may be the very one that references an
image, so a single unreadable manifest makes the whole answer *unproven*
and nothing is taken. The image a running box is using is always kept —
under `rootfs = "readonly"` that image is the box's live root.

Lock files are reclaimed too. `wormhole remove` leaves one behind on purpose:
unlinking a lock while holding it would let another start take a second,
different lock on the same box.

### `gc` reads what is here, and nothing else

Reading every box's recipe meant reaching for the resolver a *launch*
uses — and that one may fetch a pinned commit and stop the whole terminal
for an approval. A bare `wormhole gc` could therefore hit the network, take
the screen, and exit before printing a line. Worse, its answer depended on
whether anyone was watching: at a terminal it fetched and could prove an
image referenced, from cron it could prove nothing.

Whether a resolve may fetch is now something a command says rather than
something inferred further down from whether stdin is a terminal. A launch
may; a listing may not. Same store, same answer, whoever is looking.

### A recipe can name a file by its digest, and wormhole fetches it for you

A build used to fetch its own tools. Every one of those fetches was a TLS
connection opened *inside* the build box, verified against the trust store
that box happened to have — and on a network that intercepts TLS,
Cloudflare WARP or a corporate proxy, it failed with a certificate error
that named no cause. You could run a box on such a network and never build
one.

Now a recipe says what it needs:

```toml
[[image.artifact]]
url = "https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-unknown-linux-musl/rustup-init"
sha256 = "9cd3fda5fd293890e36ab271af6a786ee22084b5f6c2b83fd8323cec6f0992c1"
into = "/tmp/rustup-init"
```

Wormhole fetches it on your machine — where your resolver, your proxy and
your trust store already work — checks the digest, and binds the file into
the build box read-only. **The box opens no connection for it.** A network
that intercepts TLS has nothing to intercept, and cannot substitute the
bytes either: the digest is fixed.

This is not a new idea here, it is the old one applied evenly. The base
rootfs has always been a URL and a `sha256`, and a role has always been a
git commit whose hash is the proof. The roles in this repository were
already writing it by hand — every `wget` was followed by
`sha256sum -c -`. That pair is now one declaration, on the side of the
boundary that can be configured.

It also fixed something the digest was quietly lying about. A recipe that
said `npm install -g @anthropic-ai/claude-code` installed whatever was
newest that day, under a digest that claimed two images were the same. The
shipped manifests now pin the version, and install it with `--offline` —
which is the proof rather than the optimisation: if anything still wanted
the registry, the line would fail instead of quietly fetching.

Three rules, each refused rather than worked around: `into` must be under
`/tmp`, which is a tmpfs, so the finished image carries what the artifact
*did* and not the artifact; the file is read-only with no execute bit,
because bytes off the network are not something to run by accident; and an
artifact no `build` line could use is refused, because it would put two
byte-identical images under two digests.

### `host_ca` reaches the box that builds the image

`[access] host_ca` applied to the *running* box only. The box that builds
an image is a box too, and terminates its own TLS for whatever a recipe
cannot pin — the toolchain `rustup` fetches for itself, whatever `apk`
resolves. So the key that exists for intercepted networks was absent from
the one place those networks broke first.

It now applies to both. In the build box the bundle is bound at
`/run/wormhole-ca.crt`, and both paths it avoids are deliberate.
Not `/etc/ssl/certs/ca-certificates.crt`: `apk add ca-certificates` **writes**
that path while the build is running, so a read-only bind over it would
break the install that needs it. And not `/tmp`, which is where artifacts
land — a recipe naming that path as an `into` would be handed your
certificates where its own digest promised its own bytes.

Two corrections came with it. `host_ca` **adds** the host's roots to the
image's rather than replacing them — OpenSSL reads `SSL_CERT_DIR` as well
as the bundle and trusts the union — and the manifests that claimed the
box then trusts "what the host trusts and no more" were saying something
the code does not do. Wormhole deliberately leaves `SSL_CERT_DIR` alone:
naming it would drop the image's own roots instead.

### A build says what it is doing, and checks what `apk` left behind

A build that died printed `exit 1` and named no command. Every step now
announces itself first, so the last line printed is the one that failed.

And after `apk add`, the build refuses an image whose CA store the
packages left empty. Alpine's `ca-certificates` trigger runs
`update-ca-certificates` with its output discarded and `exit 0` after it,
so a bundle it failed to write is reported as a successful install — and
every later `https` fetch fails with a verify error naming no cause.

`wormhole gc` learned to report cached artifacts beside bases and images:
one of this repository's own is 100 MB, and a cache nothing can see is a
cache nobody reclaims.

### `host_ca = true` now means what its name says

Mounting the host's CA bundle over the box's was only half the job, and it
was the half that did not matter for the agent. Node ships a snapshot of
the Mozilla root store fixed at its release and never reads a bundle off
the filesystem at all — so on a network that intercepts TLS with its own
CA (a corporate proxy, Cloudflare One), Claude Code went on refusing to
connect while `host_ca = true` sat in the manifest looking like it had
done something.

It now also points every TLS client in the box at the bundle it mounted:
`NODE_EXTRA_CA_CERTS`, `GIT_SSL_CAINFO`, `CARGO_HTTP_CAINFO`,
`SSL_CERT_FILE`, `CURL_CA_BUNDLE`, `REQUESTS_CA_BUNDLE`. There is no single
variable that covers them — git ignores `SSL_CERT_FILE` *and*
`CURL_CA_BUNDLE`, because libcurl reads no environment at all — so all of
them are set, at one path, from one declaration. A manifest that declares
one of those itself means it and wins.

This cannot help with a CA your host's *merged* bundle does not carry.
`sudo update-ca-certificates` is what puts one there;
[what the box can reach](guide/access.md) says how to check.

### A workspace can name its role

A project either wrote out a whole recipe or everyone working on it typed
`--role X` by hand, every time, correctly, forever. There was no third
option. Now there is, and it is one line:

```toml
version = 1
role = "github:you/alphaca-java@<40 hex characters>"
```

`wormhole box` — nothing else — then starts that role, for you and for
everyone who clones the repository. The pin lives in version control and
moves in a pull request rather than in somebody's shell history.

It is not inheritance: `role` names the recipe *instead of* carrying one,
and a manifest holding both is refused rather than merged. A launch still
fetches nothing and asks nobody, so a fresh clone naming a pin you have not
approved refuses and names the `role add` that fixes it.

### Boxes can have names

An id is twelve hex characters, derived and unmemorable. Now a box can be
called something:

```sh
wormhole box --new --as api
wormhole attach api
wormhole stop api
```

Everything that takes a box takes both forms. Which one you typed comes
from the string itself, which is why a name may never be twelve hex
characters — that is what an id is, and one string cannot mean two boxes.
`wormhole ps` shows the name in a new `ALIAS` column, beside the `NAME` the
manifest gives, because several boxes share the latter and only the former
names exactly one.

### A `git worktree` does work, if it is inside the workspace

The handbook said a worktree "will not do", because its `.git` is a line of
text pointing back into the main checkout and the box sees only the
workspace it was started in.

That is right about a worktree kept *outside* the workspace and wrong about
one kept inside it. Inside, the path that line names is inside the mount,
and every git command works. It is also the better answer to the problem
that section raises — two boxes sharing one `.git/index` — because each
worktree has its own index, its own `HEAD` and its own branch, while one
object store is still shared where a clone would copy it.

```sh
git worktree add wt/feature-a
git worktree add wt/feature-b
```

### `d` in the panel says what it did, and what it could not do

Pressing `d` on a box that was not running drew the panel again and said
nothing — exactly what the panel does for a key it has never heard of.
Most rows in a panel are idle, so `d` read as broken.

It now says so, under the hints, until the next key. Pressing `d` on a box
that *is* running says that too: the kill lands when the kernel gets to
it, so without a word the row could still read `running` on the next
redraw and look like nothing had happened. A stop that fails now says why
on the panel instead of being swallowed.

### `wormhole stop <id>`

Stopping a box used to need the panel — one key press, in a screen you had
to be sitting at. A box outlives the terminal that started it, so ending
one now takes the same id everything else does:

```sh
wormhole stop a3f9c1e40b2d
```

### One role is one box, however you spell it

`--role alphaca` and `--role ./roles/alphaca` name one directory. They used
to give you two boxes, with two homes, and the second could not see the
first's history, logins or installed toolchain. Nothing said so.

A role is now identified by **where it comes from** — the canonical
directory of a local one, the repository URL of a fetched one — and that
is what decides which box a start resumes. Every spelling of one role is
one box. Re-pinning a fetched role to a newer commit keeps the box you
were working in, which is what installing it under a name already did.

Homes kept before this are matched on the reference they recorded, exactly
as they used to be, so nothing is orphaned; the first start under this
version writes the identity in.

### Roles you wrote get a name from one command

Naming a local role meant `mkdir -p` and `ln -s` into wormhole's own
config directory, because `role add` read its argument as a repository
before anything else and asked a directory for a commit.

```sh
wormhole role add ./roles/alphaca
wormhole role list
wormhole role show alphaca
wormhole role remove alphaca
```

`add` links the directory rather than copying it, so the folder you edit
stays the role. Nothing is fetched and nothing is approved: there is no
commit here to approve, and a directory can change a second after any
answer, so a gate would be a promise wormhole cannot keep. It prints the
recipe instead — and `role show` prints it again whenever you want it,
which is also the only way to read an approval screen after answering it.

`role remove` replaces the `rm -r` the handbook used to give. It unlinks
the name and never follows it, so taking a name back leaves the directory
you work in where it was.

### A bare name that misses looks next door

A word with no `/` is never read as a directory. If a role of that name is
sitting in the folder you are in, the refusal now says so:

```
$ wormhole box --role alphaca
wormhole: no role alphaca in ~/.config/wormhole/roles
  there is a role at ./alphaca — start it with `--role ./alphaca`,
  or name it with `wormhole role add ./alphaca`
```

One rule about what may name a role is also now checked where roles are
listed, not only where they are written: a directory placed under the
roles folder by hand, under a name `role add` would have refused, is no
longer offered.

### `wormhole init`

The first wall was before anything interesting: step one of the quickstart
was "write a manifest", and the smallest one it printed carried a rootfs
URL and its sixty-four hex characters to source by hand.

```sh
wormhole init
```

writes a working one — Alpine, Node, Claude Code, your credential and
nothing else of your host. It never writes over a manifest already there.
There is one starter recipe, in `templates/wormhole.toml`, and the
handbook prints that file rather than a copy of it.

### Roles can live in a repository of their own

`wormhole role add github:you/some-role@<commit sha>` installs a role that
lives somewhere else. wormhole fetches that exact commit, shows you
everything it would do, asks, and then it is a role like any other:
`wormhole box --role some-role`.

**A commit, never a branch.** A ref with no `@<sha>` is refused where you
type it. `git` checks every object it downloads against its own hash, so
the commit is the proof — the same forty characters mean the same bytes
forever, and nothing about the connection has to be trusted. A branch
would mean somebody else's push silently changes what runs on your
machine.

**You see what runs, before it runs.** A role's recipe carries shell
commands that build its image on your machine. The screen you approve now
shows all of them, along with the base it starts from, its packages, the
host paths it wants, and its environment. That screen was always missing
the build lines — the part that actually executes — so it showed the
grants and hid the point. It does not any more, for roles you wrote as
well as roles you fetched.

Approval is per commit and covers the whole machine, because a commit
names one set of bytes wherever it is used. Re-pinning a name you already
have shows the old commit, the new one and the fresh recipe, and asks
again.

**Nothing fetches or asks at launch.** By the time you start a box,
everything human is already behind you, so a role from a repository works
from a script or a timer exactly like a local one. If the commit is not on
this machine, or nobody has approved it, the launch refuses and prints the
`wormhole role add` line that fixes it. Typing a ref straight at `--role`
is the exception — that is you, at a terminal, so it fetches and asks.

Worth being plain about what this does **not** do: nothing limits what a
role may ask for. A role that asks for your whole home gets it if you
approve it. Read the screen.

### The handbook is the only documentation

Every document this repository carries is now a page in the handbook. The
working documents at the root — the concept, the plan, the status, this
file — were already rendered into it; the instructions every box hands its
agent and the project's own vocabulary are now pages too, so there is one
place to read and no second copy to drift.

The research notes on autonomous groups are gone with the feature they
described.

### Only one role ships in this repository

`alphaca-java` and `geohod-engineer` have moved to repositories of their
own — `naborka/wormhole-alphaca-java` and
`naborka/wormhole-alphaca-geohod-engineer` — and `alphaca` stays because
it is the role wormhole itself is built with. Roles were never meant to
live in the tool's own repository; now they do not have to.

### Groups are gone

`wormhole group`, `task`, `hall` and `answer` have been removed, together
with the hall protocol, the member wrapper, the roster, and the crew that
was built on them. `--hall`, `--group` and `--member` are no longer flags
on `wormhole box` or `wormhole run`, and `wormhole ps` no longer has a
GROUP column.

They did not work. Rather than leave a feature in the tool that reads as
finished and is not, the whole of it comes out — nothing about groups is
half-present. Everything that made a single box what it is stays exactly
as it was; the earlier entries below describing group work are kept
because they are what happened, not what is here now.

A box registry entry written by the older wormhole still carries a `group`
line. It keeps parsing, so a box running across the upgrade stays
listable.

### The box is told the truth about your terminal

`TERM` is only a name. Every full-screen program looks it up to find out
what the terminal can do, and the box carries only the descriptions its
image ships — which is why the box used to be told it was in an
`xterm-256color` whatever you were really running. Close, but not true, and
programs that ask about the difference got the wrong answer.

Wormhole now copies your terminal's own description out of your machine's
terminfo database into the box home on every start, so your real `TERM`
reaches the box and resolves inside it. Declare `TERM` with `default` now,
not `fixed`; the `default` is what the box is told when there was no
description to copy.

`wormhole attach` does the same. It had the opposite half of the bug:
attaching handed the box the attaching terminal's name with no description
behind it at all, so a second terminal into a box was the worst case of
both.

### The Rust boxes get a Rust that can build current code

`roles/alphaca` and `roles/crew` took their compiler from Alpine's package
list, and Alpine pins one compiler per release: 3.22 is 1.87 and always
will be. A box built from those roles could not compile a project asking
for anything newer — including wormhole itself.

Both now install rustup instead, pinned by digest like every other download
in those recipes, with `rustfmt`, `clippy` and `rust-analyzer` from the same
toolchain. Bumping the compiler is one line in the recipe.

Your crate cache still lives in the kept home, so it survives between boxes.
Nothing changes in how you use the box: `cargo`, `rustc` and the rest are on
`PATH` exactly as before.

Rebuild to get it: `wormhole build --role alphaca`, or just start a box —
the recipe changed, so the next start builds the new image.

### You no longer have to build before you start

`wormhole box` used to stop on a fresh project and tell you to run
`wormhole build` first. It now builds the image itself and says so:

```
no image for this manifest yet; building it
fetching https://…/rootfs.tar.gz
```

`wormhole group` does the same for every role its members need, after its
refusals and before the first box — so a group that cannot run does not
make you wait for a fetch to find that out.

`wormhole build` has not gone anywhere. It is now the way to pay that cost
when it suits you rather than at your next start.

Start two boxes at once on an image nothing has built and the second waits
for the first, then uses what it built. Before, both would have assembled
the same half-finished directory.

### A group can keep working when nobody is talking to it

A group used to move only when you sent it something. Now a roster can say
`tick_secs = 1800`, and when nothing is in any inbox and nothing on the
board is assigned, the supervisor wakes the lead and asks what is next.

The lead has three answers and all three are allowed: assign the next
thing, ask you about something, or say there is nothing left to do. The
last one writes a file, and while that file is there the group stays
asleep — so a group with nothing to do stops instead of inventing work.
Sending it something (`wormhole task`, or answering a question) is what
wakes it again.

Leave `tick_secs` out and nothing changes: the group answers you and
nobody else.

### A group can ask you a question, and wait as long as it takes

Any member that hits a decision a person should make writes it down and
stops. `wormhole hall` shows it above everything else, with the command
that answers it:

```
waiting on you:
  q3  from arch
    Add billing to the concept, or keep this release read-only?
    answer: wormhole answer crew q3 "…"
```

```sh
wormhole answer crew q3 "Keep it read-only. Billing is next quarter."
```

Waiting costs nothing — no process is parked and no tokens are spent,
because a member does not exist between turns. Your answer is what brings
it back, with its own question repeated inside it, since nothing on the
other side remembers asking.

While a question is open the group holds: it will not wake itself past a
decision it just said was yours, and it stops chasing the member that
asked.

### One member can be trusted with something the others are not

A roster entry can now name grants of its own:

```toml
[[members]]
name = "ship"
grants = ["~/.config/gh"]
```

That member sees that path and no other member does. It is what lets four
agents share one role and one built image while only one of them can merge
a pull request or run a release — so the members that read a repository
full of somebody else's text are not the members that can ship it.

### A group can be one box, and one is where to start

The measured evidence says extra agents make a coding task *worse*, so a
group of one is now a first-class shape rather than a degenerate case. It
gets everything: it wakes itself when idle, it can ask you and wait, and
it is told it is alone — before, it was told to split the work between
colleagues it did not have, and to read a roster listing only itself.

Add a second box for what it *is* — a credential the first one does not
hold, a context that has not read the code — not for what you hope it
will do better. The crew page opened with the numbers.

### The crew: a worked example that takes a concept to merged code

`roles/crew/` and `groups/crew/` are four boxes — plan, build, review,
ship — with a setup wizard and a mission file you can edit. It was meant
to be copied and changed.

### Work is no longer lost when an agent cannot start

A member's turn that failed used to look exactly like one that worked. The
message was filed as done, the work vanished with it, and the group went
quiet with nothing saying why. A closed usage window or an expired login
was enough.

Now a failed turn keeps its message and tries again, waiting longer each
time. After three failures the member leaves a note where you will find
it. Nothing is thrown away, and a group that is stuck says so.

A member of a group that reaches the API through the broker also works
now; before, it was pointed at a door nothing had opened.

### Give each box a clone, not a worktree

The guides used to suggest `git worktree` for a second box on the same
project. That does not work, and now they say so: a worktree keeps its
real git directory inside the main checkout, which the box cannot see, so
git inside answers `fatal: not a git repository`. Use `git clone`.

### A folder can hold as many boxes as you want

Until now one folder meant one box. A second `wormhole box` in a tree that
already had one was refused, so two agents on the same code meant two
checkouts whether you wanted them or not.

That limit is gone. A box is now a kept thing with a name — its own home,
its own history, its own logins, its own installed tools — and you can
have as many as you like, in the same folder or anywhere else.

```sh
wormhole box                 # first time here: makes a box
wormhole box                 # later: back to that same box
wormhole box --new           # another box, beside the first
wormhole ps --all            # every box you have, running or not
wormhole box --id a3f9c1e40b2d   # that exact box, whenever
```

A plain `wormhole box` goes back to the box you used last here, so typing
it twice does not quietly leave you with two. Making another is something
you ask for.

The panel (`wormhole` on its own) now lists every box, not only the
running ones. Enter does the one thing that row allows: join a box that is
running, start one that is not — in its own folder, wherever that is.

What is still refused is starting the *same* box twice, because two of
them would be writing one history and one set of settings at once.

Boxes in one folder do edit the same files, with nobody coordinating
them. That is the point, and it is worth knowing where it bites: whoever
saves last wins, and one agent running `git commit -a` will sweep up the
other's half-finished work. If you want the parallelism without that, give
each box its own `git worktree`.

Nothing to do on upgrade. Homes kept by an older wormhole are picked up as
their folder's first box, with everything in them.

### The recipe file is shorter and says what it means

`wormhole.toml` used to be a flat list of twenty-odd keys with no order to
them, so nothing on the page told you which ones cost you a rebuild. Now
each key sits in a table named after what it decides:

```toml
version = 1
name = "Alphaca"

[image]     # what gets built — change a line here and it rebuilds
[agent]     # who runs, and what it reads before starting
[access]    # what the box can reach
[runtime]   # how the box is made, and what it leaves behind
[limits]    # what it may use of the machine
[env.NAME]  # one table per environment variable
```

That grouping is the answer to the question people kept asking: editing
`[image]` rebuilds, editing anything else does not.

Several keys were renamed to say what they are. `rootfs` and `sha256`
became `[image] base` and `base_sha256`, so it is clear which file the
digest belongs to. `repositories` became `package_sources` — they were
never git repositories. `setup` became `build`, because that is when it
runs. `trust_host_ca` became `[access] host_ca`. In an environment
variable, `value` became `fixed`, which is what it actually does: ignore
the host.

`version` is now the number `1` instead of `"v1alpha1"`. It earns its
place on exactly one case — a file written for an older wormhole now says
so plainly:

```
wormhole: this wormhole reads manifest version 1, not "v1alpha1"
```

Existing manifests need rewriting; there is no automatic migration. Both
shipped roles and the example in the [manifest
reference](guide/manifest.md) are already in the new shape.

### The credential can now stay on your machine

Until now, giving a boxed agent access to Claude meant handing it your
login file. The agent held your credential, and it opened its own
connection to the internet.

Both of those are gone if you want them gone. A new command,
`wormhole broker`, runs on your machine and keeps the credential. The box
gets a private pipe to it instead — no login file, no address to dial. Ask
for it with two lines in the recipe:

```toml
[access]
broker = true
network = "none"
```

`network = "none"` means the box has no way off the machine at all. Not
"blocked" — there is simply no road. `broker = true` is what still lets the
agent talk to Claude anyway. Together they are the point the whole project
was built for.

### Several agents can now work as a team

A **group** is several boxes started together, each with its own role, its
own copy of the code, and its own memory. They share exactly one folder —
the hall — and they talk by dropping files into each other's inboxes.

The nice part: an idle member costs nothing. Nobody sits in a loop asking
"anything for me?". A member sleeps until a file lands in its inbox, does
that one job, and goes back to sleep.

```sh
wormhole group trio                  # start the team
wormhole task trio "plan the migration"   # give it work
wormhole hall trio                   # see who is doing what
```

`wormhole task` hands work to the team lead by default, or to a named
member with `--to`. `wormhole hall` is how you find out whether a team is
busy or quietly stuck.

Every member is now *told* what the shared folder means — its own name, who
the others are and what each is for, how to send a message, where to leave
a finished result. Before this, the plumbing worked but nobody had been
handed the instructions.

One supervisor watches the whole thing. If a job passes its deadline with
no result, the owner gets a reminder; if it passes twice the deadline, the
lead is told it is stuck. Each of those is said once, not every thirty
seconds.

Members can differ by model without differing by setup: a top model for the
lead, a cheap one for small mechanical jobs. That used to mean building a
separate multi-gigabyte image per member. Now it is one line.

### You can cap what a box uses

```toml
[limits]
cpu = "1.5"
memory = "512M"
pids = 256
```

If a cap cannot be applied, the box does not start. A recipe that asked for
a ceiling and quietly got none is exactly the failure a ceiling exists to
prevent.

### You can get a receipt for what the agent touched

`snapshot = true` takes a copy of your project before the box starts and
prints what actually changed when it exits:

```
workspace: 3 files changed
  added   src/broker.rs
  changed Cargo.toml
  removed notes.txt
```

Off by default, on purpose: on some filesystems an honest snapshot means
physically copying your whole project every single time, and that is not a
cost to charge you without asking.

### Boxes can start much faster

`root = "readonly"` skips the per-box copy of the image entirely. Start-up
stops getting slower as the image gets bigger. The trade is real and worth
knowing: a box in this mode cannot install new software while it runs.

### Disk space you can get back

```sh
wormhole gc            # show me
wormhole gc --delete   # take it back
```

It only removes what it can **prove** is dead — a box that has exited, a
saved home whose project folder is gone. Images are listed with their size
and never deleted, because nothing yet records which recipe built which
image, and guessing wrong costs an hour-long rebuild.

### Java and Kotlin work

A second shipped role, `alphaca-java`, with JDK 21 and 17, Gradle, Maven
and a language server. Same persona as the Rust one, different toolbox.

### Safety fixes worth naming

- **The start-up banner told the truth again.** Every box prints one line
  saying what it can reach. A box using the broker was printing "reaches
  nothing" while it was reaching Claude through the broker. The line is now
  built from the whole launch instead of three hand-picked pieces of it, so
  a future way out cannot be added without appearing there.
- **Two boxes can no longer share one project folder.** The claim is now
  held by the operating system for the life of the process, so a box killed
  at any moment leaves nothing stale and nothing another box can misread.
- **The box checks its own work.** After starting, it reads back its own
  mounts and refuses to run if anything writable was not in the plan; it
  reads back its own privileges and refuses if any were left behind. The
  plan being correct was never proof that the box matched it.
- **One question to the usage server, not six.** A team of six boxes used
  to each ask separately how much of your quota was left. Now one asks and
  the rest read the answer.
- **A single bad line no longer stops the watchdog.** A malformed line on
  the team's task board used to disable the supervisor entirely. It now
  names the bad line and reads the rest.
- **The box now knows what terminal it is in.** `TERM` was being taken from
  your machine, so a host running Ghostty or kitty named a terminal nothing
  inside the box had ever heard of, and every full-screen program in there
  — `less`, `vim`, `htop` — was left guessing. The box now names its own,
  and `COLORTERM` and `TERM_PROGRAM`, which need no lookup table, carry the
  real terminal's identity and its colours in instead. A test keeps every
  shipped manifest honest about this.

### Handbook

The manifest reference was missing five settings that the code has been
reading for a while — `network`, `broker`, `root`, `snapshot` and
`[limits]`. All five are documented now, with what each one trades away.

New page for the broker. The security page now covers what the box can
*dial*, not only what it can *see*. The groups page no longer opens with a
warning that contradicts its own ending.

## Earlier

**A box at all.** One recipe file, `wormhole.toml`, builds an image and
runs a coding agent inside it, with permission prompts off — because the
box, not the prompt, is what holds the line. The agent sees your project
folder, the paths you named, and nothing else.

**`wormhole doctor`** checks your machine and says plainly what will and
will not work.

**Roles** let one recipe be used from any project folder. **The panel**
(just type `wormhole`) lists running boxes, previews exactly what a new one
would be able to see, and starts it. **`wormhole ps`** and
**`wormhole attach`** show what is running and open a second terminal into
it. **`wormhole usage`** shows what is left of your Claude quota, and the
same reading appears in the agent's status bar while you talk to it —
fetched on your machine, so the box needs no credential to display it.
