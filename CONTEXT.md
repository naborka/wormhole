# wormhole

Runs AI coding agents with every permission on, inside a box. The agent is treated as hostile: it sees one folder, holds only the login you give it, and reaches the internet, not your machine.

## Language

One name per thing. The docs, the code and the error messages use these words exactly this way.

### Core

**Workspace**:
The folder you run wormhole in, known by its absolute path. The only host folder a box writes.
_Avoid_: project, repo, working directory. This repository is also a Cargo workspace; say "Cargo workspace" for that one.

**Manifest**:
`wormhole.toml`, the whole recipe for a box: image, agent, access, environment. A workspace has one, and so does a role.
_Avoid_: config, settings, profile

**Box**:
A kept home with an id, plus the sandbox that runs from it. Made from one manifest and one product, both fixed for its life. Runs in one workspace at a time.
_Avoid_: container, sandbox, VM

**Shared box**:
A box that has run in more than one workspace, so each workspace's agent can read what the others left in its home. Made by `resume = "anywhere"` in a role, or by `--id` in a new folder. A workspace's own manifest never makes one.
_Avoid_: global box, pooled box

**Agent**:
The process running in a box, assumed hostile.
_Avoid_: bot, assistant

**Product**:
The vendor CLI a box runs: `claude`, `codex`, `grok`, `kilo`, `gemini` or `agy`. Set by `[agent] run` or `--run`.
_Avoid_: agent (that is the process), client, runner, backend

**Session**:
One terminal attached to a box. The start opens the first; `wormhole attach` opens more.
_Avoid_: tab, instance, agent run

**Role**:
A folder holding a manifest and the files it names (instructions, preflight hook, rules), not tied to one workspace. Reached by path, installed name or pinned commit: three ways to one role. Offering several products still makes it one role.
_Avoid_: profile, template, persona

**Source**:
Where a role comes from, and so which role it is: its folder on this machine, or its repository URL. With the product, it decides whether two starts mean the same box.
_Avoid_: origin, identity, ref (a ref is what you type)

**Alias**:
A name you give a box or a role. Local and changeable; one alias names one box. A box's alias cannot look like an id.
_Avoid_: name (a manifest has one too), label, tag, handle

**Boundary**:
The namespaces a box runs behind: user, mount, UTS, IPC, PID and, unless `network = "host"`, network.
_Avoid_: jail, isolation level

### Images

**Base**:
The root filesystem tarball a manifest names by URL and digest, checked before it is unpacked.
_Avoid_: distro, rootfs image

**Artifact**:
A file the recipe names by URL and digest, fetched on the host and handed to the build read-only. The box never downloads it.
_Avoid_: download, asset, dependency

**Image**:
The finished read-only tree: base, packages, build lines. Named by a digest of `[image]`, so only an `[image]` change rebuilds it.
_Avoid_: layer, snapshot, container image

**Home**:
The box's `$HOME`, kept between starts: logins, history, installed tools. The agent owns it, so wormhole keeps nothing it relies on there.
_Avoid_: home volume, state dir

### A box's life

**Key**:
A box's name on disk: its workspace folder's name plus its id, like `proj-a3f9c1e40b2d`. The home, the lock and the record all use it.
_Avoid_: slug, path, dirname

**Record**:
What wormhole knows about a box: its workspaces, role, product and alias. Kept on the host side, never in the home.
_Avoid_: stamp, metadata, box file

**Resume**:
Starting a kept box again. A bare `box` resumes a free box of the same role and product that already ran here; `resume = "anywhere"` widens that to any workspace.
_Avoid_: reuse, reattach (that is `attach`)

**Claim**:
The lock a running box holds. Can't take it? The box is running. Every command that touches a home takes it first.
_Avoid_: lock (that is the file), pidfile, mutex

**Stop**:
Ending a box's process. The home stays, and the next start picks up where it was.
_Avoid_: kill, close, delete

**Reset**:
Emptying a box's home but keeping the box: same id, alias, workspaces and role.
_Avoid_: clear, wipe, reinit

**Remove**:
Taking a box away for good, home included. wormhole never does it on its own.
_Avoid_: delete, destroy, prune

### What `gc` can prove

`gc` deletes only what it can prove, and each verdict says what was proven.

**Dead**:
Proven finished with: a box folder whose process is gone, a home nothing can start again, a lock or record whose box is gone or dead, a build's lock nobody holds. `--delete` takes it.

**Live**:
In use. Never taken.

**Unreferenced**:
No box on this host starts from it. Weaker than dead, so taking it also needs `--unreferenced`.
_Avoid_: unused, orphaned, stale

**Unproven**:
A recipe could not be read, so nothing is proven either way. Reported, never taken.

### What a box can reach

**Grant**:
A host path named in `[access] grants`, mounted read-only, or in `writable`, read-write. A relative one is in the workspace. There are none by default except the workspace's `.git`, read-only.
_Avoid_: permission, allow rule, exception

**Credential**:
A secret that belongs to the host. It reaches a box only through a credentials mode or a grant.
_Avoid_: token, key, secret

**Credentials mode**:
How the agent gets its login: `none` (log in inside the box), `copy` (your files, copied in once) or `share` (your file, mounted read-write). Set by `[access] credentials` or `--credentials`.
_Avoid_: auth mode, login sharing

**Declared variable**:
An environment variable named in `[env]` or by `--env`, the only kind that reaches a box. `fixed` never moves, `default` fills a gap, `ask` asks once and keeps the answer, masked.
_Avoid_: passed variable, env override

**Baked env**:
The environment a start works out and keeps for the box's life. What `wormhole ps <id>` shows and every session starts from.
_Avoid_: snapshot, cached env

**Refresh**:
What `attach` does to the baked env: your exported value wins, and `fixed` never moves. It reaches new sessions only.
_Avoid_: sync, reload

### Roles from git

**Pin**:
The commit a remote role is installed at. A ref without one is refused.
_Avoid_: version, tag, revision

**Checkout**:
The fetched commit on disk. Never changed, and shared by every role pinned to it.
_Avoid_: clone, cache

**Approval**:
Your yes after seeing the whole recipe. A pinned role is approved at `role add`, once per commit, for the whole machine. A recipe on this machine is approved by its exact text in its own file at its first start; any change, or the same text in another file, needs a new yes. With no terminal to ask on, the start is refused.
_Avoid_: trust, consent, permission

### Safety

**Launch assertion**:
A check made before the agent gets the terminal. If it fails, the box does not start.
_Avoid_: health check, warning

**Banner**:
The last line of a start, listing what the box got beyond the baseline. No extras, no line.
_Avoid_: status line, header

**Panel**:
What bare `wormhole` opens: every box, role and stored thing, with the full preview before a start.
_Avoid_: TUI, dashboard, control panel
