# Roles

A role is a box recipe that is not tied to one workspace: persona, image,
and a hook that sets up tools. Point wormhole at it from any workspace.

```
my-role/
  wormhole.toml       # the recipe: image, agent, access, env
  ROLE.md             # persona, named by `[agent] instructions`
  hooks/preflight.sh  # runtime setup, named by `[agent] preflight`
  rules/rust.md       # read on demand, named by `[agent] rules`
```

This repository ships `alphaca`. It can run as claude, codex, grok or kilo.

## Role vs product

| | |
|---|---|
| **Role** | Who it is. One directory. |
| **Product** | Which CLI: `claude`, `codex`, `grok` or `kilo`. |

Same role, one box per CLI: own home, login, history.

```sh
wormhole box --role alphaca            # pick which CLI
wormhole box --role alphaca --run grok # skip the pick
```

A kept box resumes the CLI it already runs. Off a terminal, a new box
needs `--run`.

## One box for every project

By default a role gets a box per workspace: every new project logs in
again and runs the whole hook from scratch. A role that serves many
projects the same way can keep one box instead:

```toml
[agent]
resume = "anywhere"
```

A bare start in any workspace then resumes the role's most recently used
free box, one that already ran here first. The login, the CLI and
everything the hook installed are made once. `alphaca` says this.

The trade is reach. One home holds every project's transcripts and
whatever each session wrote into its settings, and an injection in one
project reaches the next through them. Say `anywhere` for a role you use
on projects you would trust with each other. Any role's box can still be
shared once, on purpose, with `wormhole box --id <box>` in the new
workspace. See [one box, many workspaces](boxes.md#one-box-many-workspaces).

## The hook: skills, MCP, plugins

Before the agent starts, `hooks/preflight.sh` runs *inside the box*, in
the box's kept home, with `WORMHOLE_RUN` set to `claude`, `codex`,
`grok` or `kilo`. One box is one product. Set up that product and
nothing else.

Nothing here is a wormhole schema. The hook calls each CLI's own
commands, so wormhole never lags behind a CLI it does not control.

Seven rules:

1. **Branch on `WORMHOLE_RUN`.** Each product has its own binary, its own
   MCP command and its own idea of a plugin.
2. **Map the product name for every tool that has its own.** The `skills`
   installer calls Claude Code `claude-code`. Pass it `claude` and it
   refuses with "Invalid agents" and installs nothing.
3. **Install into `$HOME`, never into the cwd.** The box's cwd is the
   user's workspace. `skills add` without `-g` writes `.claude/skills` and
   `.agents/skills` into their project. With `-g` it writes into the kept
   home, which survives between boxes.
4. **Warn and go on when an extra fails.** `exit 1` only when the CLI
   itself is missing: a failing hook stops the box, and a box with no
   skills is still a box.
5. **Do once what only needs doing once.** The hook runs on every start,
   but skills, MCP servers and plugins land in the kept home and stay
   there. Guard them with a stamp named by the digest of the part it
   guards, written only when every step worked: an edit to that part runs
   them again, a warning retries them next start, and nothing else does.

   ```sh
   # once
   stamp="$HOME/.cache/my-role/setup-$(sed -n '/^# once$/,$p' "$0" | sha256sum | cut -c1-16)"
   [ -f "$stamp" ] && exit 0
   # ... skills, MCP, plugins; any failure leaves ok=0 ...
   [ "$ok" -eq 1 ] && mkdir -p "$(dirname "$stamp")" && : >"$stamp"
   ```

   Keep what should stay current, like updating the CLI itself, above
   the guard.

6. **Install a CLI the way its own installer does.** A CLI is often a
   tree, not a binary: codex spawns `codex-code-mode-host` from beside
   its own real path, so a lone `codex` binary starts, reports the right
   version, and then fails mid-task with "host executable was not
   found". Kilo reads its grammars from beside itself the same way. Take
   the vendor's whole package and link to it, so the next helper it adds
   arrives on its own.

   ```sh
   # the tree moves as one, once its binary runs; $HOME/.local/bin/codex
   # is a link into it
   curl -fsSL --speed-limit 1024 --speed-time 30 ".../codex-package-$musl.tar.gz" \
       | tar -xz -C "$pkg.new"
   "$pkg.new/bin/codex" --version >/dev/null || exit 1
   rm -rf "$pkg" && mv "$pkg.new" "$pkg"
   ln -sfn "$pkg/bin/codex" "$bin/codex"
   ```

   A connect timeout does not end a download that stalls; the speed floor
   does. Without it one stalled transfer holds the start open for good.

7. **Name and pin what you install.** A skill is instructions the agent
   follows. `--skill '*'` hands the box whatever a third party added this
   week, and an unpinned commit changes how the box behaves between
   starts. It is a context budget as well: every installed skill's
   description sits in the model's prompt for the whole session, so a
   skill nobody uses is paid for on every message. Measured in `alphaca`
   on 2026-09-20: 59 skills installed, 37 of them in the listing, about
   1,900 tokens a session; the named set is 21 skills and about 1,000.

   Let the hook own the set, or an earlier run's picks stay forever:

   ```sh
   npx -y skills remove --all -g   # then add the ones this hook names
   ```

   Same for a CLI's own rule bundles. A skill that loads 265 rules in one
   file costs ~9,500 tokens the moment it is invoked; the same guidance as
   a `rules` file the persona points at costs a fraction, and lives in
   your repository where you can read it.

The shipped `alphaca` hook does exactly this. Measured on 2026-09-13,
one `skills add` of `mattpocock/skills` took 3.6 s into an empty home and
2.6 s again into one that already had them: the installer fetches every
time, so without rule 5 a start pays that for each repository. The shape,
cut down:

```sh
#!/bin/sh
set -eu
run="${WORMHOLE_RUN:?}"

case "$run" in                       # the CLI, and each tool's name for it
    claude) install_claude; skills_agent=claude-code ;;
    codex)  install_codex;  skills_agent=codex ;;
    grok)   install_grok;   skills_agent=grok ;;
    kilo)   install_kilo;   skills_agent=kilo ;;
    *) echo "unknown product $run" >&2; exit 1 ;;
esac

# skills: named, from a pinned commit; -g keeps them out of the workspace
npx -y skills remove --all -g </dev/null >/dev/null 2>&1 || true
git init -q "$src" && git -C "$src" fetch -q --depth 1 "$repo_url" "$sha" \
    && git -C "$src" checkout -q FETCH_HEAD
npx -y skills add "$src" -s tdd -s code-review -a "$skills_agent" -g --yes </dev/null \
    || echo "WARN: skills add failed" >&2

# MCP: every CLI has `mcp add`, each with its own config file
"$run" mcp add context7 -- npx -y @upstash/context7-mcp </dev/null \
    || echo "WARN: context7 failed" >&2

# plugins: claude only; codex, grok and kilo have no analogue
if [ "$run" = claude ]; then
    claude plugin marketplace add anthropics/claude-plugins-official </dev/null
    claude plugin install rust-analyzer-lsp@claude-plugins-official </dev/null \
        || echo "WARN: plugin failed" >&2
fi
```

`</dev/null` on each call: the hook has no terminal to answer with, and a
tool that waits for one hangs the start.

No secrets in the hook. A key belongs in `[env] ask`, which hands it to
the box masked; the login belongs to `[access] credentials`.

## Rules the agent reads on demand

A persona read at every start costs context on every task. Rules that
apply to one kind of work belong in their own file, read only when that
work comes up:

```
my-role/
  ROLE.md          # who it is, and which rule file to read when
  rules/rust.md    # one subject per file
```

```toml
[agent]
instructions = "ROLE.md"
rules = "rules"
```

Every file in `rules/` lands in `~/rules/` in the box home. Nothing reads
it at start. `ROLE.md` does the pointing:

```markdown
## Rules on demand

- Rust (`.rs`, `Cargo.toml`, benchmarks): read `~/rules/rust.md` first.
```

Three rules:

1. **One subject per file.** The agent loads a whole file; a file that
   mixes subjects loads both every time.
2. **Name the trigger in the persona.** Which files, and the work that
   calls for each. A rule file nothing points at is never read.
3. **Edit the role, never the box.** `~/rules/` is a copy the agent may
   write; every start throws it away and copies the role's files again.
   The role directory itself is never in the box.

## The three ways to name one

`--role` takes exactly one of these, and tells them apart in this order:

| What you type | What it means |
|---|---|
| `--role github:you/role@<sha>`, `--role https://…@<sha>` | a pinned commit in a git repository |
| `--role ./my-role`, `--role /abs/path` | that directory, right there |
| `--role alphaca` | a role installed under `~/.config/wormhole/roles/` |

A transport is checked first, because every remote form also contains a
`/` and the path rule would otherwise swallow it. Anything with no
transport and a `/` is a path; anything else is an installed name.

A bare word is **never** read as a directory in the folder you are in. If
one of that name is sitting there, the refusal says so and gives you both
commands:

```
$ wormhole box --role alphaca
wormhole: no role alphaca in ~/.config/wormhole/roles
  there is a role at ./alphaca — start it with `--role ./alphaca`,
  or name it with `wormhole role add ./alphaca`
```

An explicit `--role` beats the workspace's own `wormhole.toml`: the flag
is you speaking, the file is a default.

## A workspace that names its role

A project can say which role it uses, in one line, and then nobody types
`--role` at all:

```toml
# wormhole.toml: the whole file
version = 1
role = "github:you/alphaca-java@<40 hex characters>"
```

```sh
wormhole box     # that role, for you and for everyone who clones this
```

The pin lives in version control and moves in a pull request, rather than
in whichever shell history happens to be right.

**Not inheritance.** `role` names the recipe *instead of* carrying one. A
manifest with `role` and `[image]` together is refused, not merged:
merging is where a key like this turns into an override system nobody can
predict.

**A launch still fetches nothing and asks nobody.** A fresh clone whose
manifest names a pin this host has not approved refuses and names the
`wormhole role add` that fixes it, exactly as typing that ref at `--role`
does. Cloning a repository causes nothing to be fetched and nothing to run.

### Three ways to name one role, not three roles

Which of the three you type changes nothing about *which box you get*. A
role is identified by where it comes from, the directory a local one
lives in, the repository a fetched one came from, so all of these resume
the same box, with the same home, history and toolchain:

```sh
wormhole box --role alphaca          # installed by that name
wormhole box --role ./roles/alphaca  # the same directory, spelled out
wormhole box --role ~/work/alphaca   # the same directory again
```

The commit is which *version* of a fetched role you are on, not which role
it is, so re-pinning to a newer commit keeps the box you were working in
rather than starting a stranger.

Two different roles stay two boxes. That is the whole reason a role is
part of a box's identity: a box's home carries that role's toolchain and
persona, and resuming across roles would be the wrong home wearing the
name of continuity.

See [role vs product](#role-vs-product) for `--run`.

## Managing what is installed

```sh
wormhole role add <dir|ref>  [--as <name>]   # install one, from either kind of source
wormhole role list                           # what is installed, where it points, whether it can start
wormhole role show <name|dir>                # the whole recipe, without installing
wormhole role remove <name>                  # take the name back
```

`role list` is the only way to see what is installed without opening the
panel:

```
$ wormhole role list
NAME     FROM                                        STATE
alphaca  /home/me/work/alphaca                       ready
java     https://github.com/you/role at 1b2c3d4e5f60  ready
old      https://github.com/you/x at 9f8e7d6c5b4a     needs `role add` to fetch
```

`role show` puts up the same screen `role add` asks with, grants, CA
trust, DNS, environment, hooks, the base tarball and its digest, every
artifact the build is handed with its URL and digest, the package list and
every build line, and installs nothing. It is a dry run
for `--role`, and the only way to read an approval screen again once you
have answered it.

`role remove` takes a name, never a path, and never deletes a recipe.
For a local role it removes the link and leaves the directory you work in
exactly where it was. For a pinned role it removes the pointer. A role
directory you wrote by hand under `~/.config/wormhole/roles/` is refused:
delete that one yourself.

## From a git repository

```sh
wormhole role add github:you/your-role@<40 hex characters>
```

wormhole fetches that commit, shows you everything the role asks for, and
asks before anything is kept. Then it is a role like any other: the same
name, the same panel entry, the same `--role`:

```sh
wormhole box --role your-role
```

The name defaults to the repository's; `--as <name>` overrides it:

```sh
wormhole role add github:you/wormhole-role-java@<sha> --as java
```

To move a role to a newer commit, run `role add` again with the new sha.
wormhole prints the old commit and the new one, shows the fresh recipe,
and asks again: a re-pin is where a role's grants and build shell can
change under a name you already trust.

To remove one:

```sh
wormhole role remove your-role
```

### The commit is the pin, and there is no other kind

A ref with no `@<sha>` is refused where you type it. `git` verifies every
object it receives against its own hash, so the commit id is the proof:
nothing about the transport is trusted, and the same forty characters mean
the same bytes forever.

| Form | |
|---|---|
| `github:owner/repo@<sha>` | shorthand for the `https://` form |
| `https://host/owner/repo@<sha>` | |
| `git@host:owner/repo@<sha>`, `ssh://…@<sha>` | over SSH |
| `file:///path/to/repo@<sha>` | a repository on this machine |

wormhole runs `git` and asks for no credentials of its own, so a **private**
repository needs a form your `git` can already authenticate, usually
`git@host:owner/repo`, since `github:` expands to `https://` and a plain
https fetch of a private repository has nothing to authenticate with.

### What you are approving

A role's `[image] build` is arbitrary shell. It runs on your machine, in
a throwaway box with nothing of yours mounted, when its image is built.
Its grants then decide what the running box sees. Before anything is kept, wormhole shows you the whole
recipe, grants, CA trust, DNS, environment, hooks, the base tarball and
its digest, the package list, and every build line, and waits.

Approval is per commit, and host-wide. Approve `you/role@<sha>` once and it
is approved in every workspace on this machine, because a commit names the
same bytes wherever it is used. A different commit is a different pin with
no approval at all.

**What approval does not bound:** nothing limits what a role may ask for.
A role that asks for `~` gets your whole home, read-write, if you approve
it. The preview is what stands there: read it. See
[what the box can reach](access.md).

### Where it lands, and what a launch will not do

The pointer, the URL and the commit, is written to
`~/.config/wormhole/roles/<name>/source.toml`, which is small enough to
read and diff. The fetched commit itself goes under
`~/.local/share/wormhole/checkouts/<sha>`, beside the images and bases it
is exactly like: named by a digest, never modified, shared by every role
pinned to it.

**A launch of a pinned role never fetches and never asks.** If the
checkout or the approval is missing, `wormhole box --role <name>` refuses
and names the `role add` that fixes it. That is what lets a role from a repository be used from a
script or a scheduled run: by the time anything launches, the network and
the human decision are already behind it.

The one exception is a ref typed straight at `--role`, with no install:

```sh
wormhole box --role github:you/role@<sha>
```

That is a person present at a terminal, so it fetches and asks. With no
terminal on stdin it refuses like everything else: a question nobody can
see is never treated as answered.

## From a folder on this machine

**Straight from the directory, nothing installed.** Any argument with a `/`
and no transport in front of it is the role's directory itself. This is
how you try one out, and how you work on one you are writing:

```sh
wormhole box --role ./roles/alphaca
wormhole box --role ~/work/my-role
```

Edits to that directory take effect on the next start: there is no copy
and no cache of the files, so the directory is always what runs.

**Installed by name.** Give it a name once and type the name after that:

```sh
wormhole role add ./roles/alphaca
wormhole box --role alphaca
```

`role add` on a directory links it rather than copying it, so the
directory you edit stays the role: a copy would leave the name quietly
running whatever the recipe said on the day you installed it. The name
defaults to the directory's; `--as <name>` overrides it.

Nothing is fetched. `role add` prints the recipe, and `wormhole role show`
prints it again whenever you want it. The approval comes at the first
start: a role kept in a directory is approved by the text of its
manifest, so the first `wormhole box --role <name>` on a terminal shows
what it grants and asks, and asks again only when the manifest changes.

Either way, the first start builds the role's image. `wormhole build
--role alphaca` does the same thing ahead of time, if you would rather
wait for it then than at the start of a session.

An installed role shows up in the panel (`wormhole`, then `n`) alongside
the workspace's own manifest. If `run` lists several products, `n` asks
which CLI next. Then the permission preview. A `--role ./path` does not
show in that list: it was never installed. One `role add` puts it there.

A role is also part of a box's identity, and it is *where the role comes
from* that counts, never how you spelled it. See
[three ways to name one role](#three-ways-to-name-one-role-not-three-roles)
above, and [boxes](boxes.md).

## How a role's files reach the box

The role directory itself is never mounted into the box. Its files
travel by seeding into the box's kept home before start:

- `[agent] instructions` is composed after the built-in instructions into
  one canonical `AGENTS.md` at the box home root; the path the agent
  actually reads gets a pointer to it, `.claude/CLAUDE.md` holding
  `@~/AGENTS.md`, or a symlink at `.codex/AGENTS.md`,
  `.grok/rules/AGENTS.md` and `.config/kilo/AGENTS.md`, so the text
  exists once however many agents learn to read it. Both are rewritten on
  every start, so a line a tool appends to either lives one session; text
  that must stay belongs in the role's instructions
- `[agent] preflight` is copied to `.wormhole/preflight` in the box home
  and run from there, fresh on every start, with `WORMHOLE_RUN` set to the
  product this box is. Removed when the manifest stops naming one, so
  nothing stale survives a recipe change
- `[agent] rules` is copied file by file to `rules/` in the box home, fresh
  on every start and gone when the manifest stops naming it. Nothing reads
  them at start: the instructions say which file to read when, so a rule
  set costs context only when its subject comes up

A hook the manifest names but the role does not carry stops the launch on
the host, with the path in the error.

## Writing a shareable role

Keep host specifics out. The tools that make that possible:

- `~` in `[access] grants` expands to whoever's home is running it
- `[[image.artifact]]` for everything the build installs from the network:
  a URL and a `sha256`, fetched on *their* host and proved before their
  build box starts. A role written this way builds on a network that
  intercepts TLS, because its build opens no TLS connection, and it
  installs the same bytes on every machine, which a `wget` in
  `[image] build` could not promise
- `[access] host_ca = true` for what a recipe cannot pin (the toolchain
  `rustup` fetches for itself, whatever `cargo` reaches at run time)
  instead of granting a CA bundle path; wormhole finds the host's bundle
  wherever its distro keeps it
- `default`-style env for the user's own keys; `fixed`-style only for
  paths inside the box

What a shared role still means on someone else's machine: every grant and
trust in it is granted from *their* host, to a box running on *their*
machine. The [access model](access.md) explains what each grant carries.

To publish one, put the role at the repository root (`wormhole.toml`
beside `ROLE.md` and `hooks/`) and tell people the commit. A repository
with no `wormhole.toml` at its root is refused at the fetch, so a role in a
subdirectory is not installable; give it a repository of its own.
