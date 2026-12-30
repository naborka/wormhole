# Roles

A role is a box recipe that is not tied to one workspace: an image,
instructions for the agent, and a hook that sets up tools. Use it from
any workspace.

```
my-role/
  wormhole.toml       # the recipe
  ROLE.md             # instructions, named by [agent] instructions
  hooks/preflight.sh  # setup, named by [agent] preflight
  rules/rust.md       # read on demand, named by [agent] rules
```

This repository ships `alphaca`. It runs as claude, codex, grok, kilo or
Antigravity CLI (`agy`).

## Go Triad

Run `wormhole box --role ./roles/go-triad` from this repository. Enter a
personal OpenCode Go key at the masked `ANTHROPIC_AUTH_TOKEN` prompt. For
DeepSeek, a workspace owner or admin selects **Global** once under **Settings
› Privacy › Regions** in OpenCode Console. Wormhole configures Claude Code on
every start. It points Claude Code at DeepSeek V4.1 Flash for every task,
including subagents and background calls, and offers no other model. OpenCode
picks the release behind that name. Retention and training terms change: read
the privacy page before you send private code.
[OpenCode Go setup](https://opencode.ai/docs/console/harnesses/claude-code/#go)
· [Region settings](https://opencode.ai/docs/console/go/#enable-restricted-models)
· [Go privacy](https://opencode.ai/docs/console/go/#privacy)

`ROLE.md` holds one method for any work, code or not: problem, requirements,
decisions, whole, trial. Before it changes a file, the agent posts a short
brief: the requirements as yes-or-no questions, and each decision with the
approach it turned down. It goes on without waiting, so interrupt it when the
brief is wrong. What only code needs is in `rules/code.md`. The hook adds one
line, `rules/reminder.md`, beside every request, because the agent otherwise
skips the brief on work it finds easy.

## Role and product

The role is who the agent is. The product is which CLI runs it:
`claude`, `codex`, `grok`, `kilo`, `gemini` or `agy`. One role gives one box
per product, each with its own home, login and history.

```sh
wormhole box --role alphaca             # asks which CLI
wormhole box --role alphaca --run grok  # does not ask
```

A kept box resumes the CLI it already runs. With no terminal, a new box
needs `--run`.

## One box for every project

`resume = "anywhere"` in `[agent]` gives the role one box for all your
workspaces: log in once, set up once. `alphaca` does this. The cost is
that one home holds every project's history, so a poisoned input in one
project can reach the next. Use it for projects you would trust with
each other. See [one box, many workspaces](boxes.md#one-box-many-workspaces).

## The hook: skills, MCP, plugins

Before the agent starts, `hooks/preflight.sh` runs inside the box, in
its home, with `WORMHOLE_RUN` set to `claude`, `codex`, `grok`, `kilo`
`gemini` or `agy`. A box is one product; set up that one. The hook uses each
CLI's own commands, so wormhole never falls behind a CLI.

What makes a good hook:

1. **Branch on `WORMHOLE_RUN`.** Each CLI has its own binary, its own
   MCP command and its own idea of a plugin.
2. **Use each tool's own name for the CLI.** The `skills` installer
   calls Claude Code `claude-code` and Gemini CLI `gemini-cli`. Pass it
   `claude` and it installs nothing.
3. **Install into `$HOME`, never the current folder.** The current
   folder is the user's project. `skills add -g` writes into the kept
   home instead. `mcp add` needs `-s user` in claude, which otherwise
   adds a server for the current folder alone, and in gemini, which
   otherwise writes the project's settings.
4. **Warn and carry on when an extra fails.** `exit 1` only when the CLI
   itself is missing, because a failing hook stops the box.
5. **Do one-time work once.** Skills, MCP servers and plugins stay in
   the home. Guard them with a stamp named after a hash of the guarded
   part, written only when every step worked. Editing that part runs it
   again, and so does a step that failed last time.

   ```sh
   # once
   stamp="$HOME/.cache/my-role/setup-$(sed -n '/^# once$/,$p' "$0" | sha256sum | cut -c1-16)"
   [ -f "$stamp" ] && exit 0
   # ... skills, MCP, plugins; any failure sets ok=0 ...
   [ "$ok" -eq 1 ] && mkdir -p "$(dirname "$stamp")" && : >"$stamp"
   ```

   Keep what should stay current, like updating the CLI, above the
   guard.
6. **Install a CLI the way its own installer does.** A CLI is often a
   folder, not one binary. A lone `codex` starts fine, then fails
   mid-task with "host executable was not found". Unpack the vendor's
   whole package and link to it:

   ```sh
   curl -fsSL --speed-limit 1024 --speed-time 30 ".../codex-package-$musl.tar.gz" \
       | tar -xz -C "$pkg.new"
   "$pkg.new/bin/codex" --version >/dev/null || exit 1
   rm -rf "$pkg" && mv "$pkg.new" "$pkg"
   ln -sfn "$pkg/bin/codex" "$bin/codex"
   ```

   The speed floor matters: a connect timeout does not end a download
   that stalls.
7. **Name and pin what you install.** A skill is instructions the agent
   follows. `--skill '*'` hands the box whatever a stranger added this
   week, and every installed skill's description costs tokens on every
   message. Clear the old set first with `npx -y skills remove --all -g`,
   then add the ones you name.

Give every command `</dev/null`: the hook has no terminal, and a tool
waiting for input hangs the start. Keep secrets out of the hook. Keys go
in `[env] ask`, and the login in `[access] credentials`.

The `alphaca` hook, cut down:

```sh
#!/bin/sh
set -eu
run="${WORMHOLE_RUN:?}"

case "$run" in                       # the CLI, and each tool's name for it
    claude) install_claude; skills_agent=claude-code ;;
    codex)  install_codex;  skills_agent=codex ;;
    grok)   install_grok;   skills_agent=grok ;;
    kilo)   install_kilo;   skills_agent=kilo ;;
    gemini) install_gemini; skills_agent=gemini-cli ;;
    *) echo "unknown product $run" >&2; exit 1 ;;
esac

# skills: named, from a pinned commit; -g keeps them out of the workspace
npx -y skills remove --all -g </dev/null >/dev/null 2>&1 || true
git init -q "$src" && git -C "$src" fetch -q --depth 1 "$repo_url" "$sha" \
    && git -C "$src" checkout -q FETCH_HEAD
npx -y skills add "$src" -s tdd -s code-review -a "$skills_agent" -g --yes </dev/null \
    || echo "WARN: skills add failed" >&2

# MCP: every CLI has `mcp add`, each with its own config file and scope
case "$run" in
    claude) claude mcp add -s user context7 -- npx -y @upstash/context7-mcp ;;
    gemini) gemini mcp add -s user context7 npx -y @upstash/context7-mcp ;;
    *) "$run" mcp add context7 -- npx -y @upstash/context7-mcp ;;
esac </dev/null || echo "WARN: context7 failed" >&2

# plugins: claude only
if [ "$run" = claude ]; then
    claude plugin marketplace add anthropics/claude-plugins-official </dev/null
    claude plugin install rust-analyzer-lsp@claude-plugins-official </dev/null \
        || echo "WARN: plugin failed" >&2
fi
```

## Rules the agent reads on demand

Instructions are read at every start, so they cost context on every
task. Rules for one kind of work belong in their own file, read only
when that work comes up.

```toml
[agent]
instructions = "ROLE.md"
rules = "rules"
```

Each file in `rules/` lands in `~/rules/` in the box. Nothing reads it
at start; `ROLE.md` says when:

```markdown
## Rules on demand

- Rust (`.rs`, `Cargo.toml`, benchmarks): read `~/rules/rust.md` first.
```

- One subject per file, because the agent reads whole files.
- Name the trigger in `ROLE.md`, or the file is never read.
- Edit the role, never the box. `~/rules/` is copied again on every
  start.

## Naming a role

`--role` takes one of three forms:

| You type | It means |
|---|---|
| `github:you/role@<sha>`, `https://…@<sha>` | a pinned commit in a git repository |
| `./my-role`, `/abs/path` | that folder |
| `alphaca` | a role installed under `~/.config/wormhole/roles/` |

Anything with a transport is remote, anything else with a `/` is a
folder, and the rest are installed names. A bare word is never read as a
folder where you stand. If there is one, the error says so:

```
$ wormhole box --role alphaca
wormhole: no role alphaca in ~/.config/wormhole/roles
  there is a role at ./alphaca — start it with `--role ./alphaca`,
  or name it with `wormhole role add ./alphaca`
```

All the ways to reach one role resume the same box:

```sh
wormhole box --role alphaca
wormhole box --role ./roles/alphaca
wormhole box --role ~/work/alphaca
```

A role is known by where it comes from, not by how you spell it. Moving
a fetched role to a newer commit keeps your box too. Two different roles
are always two boxes.

`--role` wins over the workspace's own `wormhole.toml`.

## A workspace that names its role

```toml
# wormhole.toml, the whole file
version = 1
role = "github:you/alphaca-java@<40 hex characters>"
```

Now a bare `wormhole box` uses that role, for everyone who clones the
repository, and the pin moves in a pull request. `role` beside `[image]`
is refused: nothing is merged.

A fresh clone still fetches nothing and runs nothing. If the pin is not
approved on this machine, the start refuses and names the `wormhole role
add` to run.

## Managing installed roles

```sh
wormhole role add <dir|ref> [--as <name>]  # install
wormhole role list                         # what is installed, and whether it can start
wormhole role show <name|dir>              # the whole recipe, without installing
wormhole role remove <name>                # uninstall
```

```
$ wormhole role list
NAME     FROM                                        STATE
alphaca  /home/me/work/alphaca                       ready
java     https://github.com/you/role at 1b2c3d4e5f60  ready
old      https://github.com/you/x at 9f8e7d6c5b4a     needs `role add` to fetch
```

`role show` prints the screen `role add` asks with, and installs
nothing.

`role remove` takes a name, never a path, and never deletes a recipe. It
removes the link to a local role, or the pointer to a pinned one. A role
folder you wrote by hand under `~/.config/wormhole/roles/` is refused:
delete that one yourself.

## From a git repository

```sh
wormhole role add github:you/your-role@<40 hex characters> --as java
wormhole box --role java
```

wormhole fetches that commit, shows everything the role asks for, and
asks. The name defaults to the repository's. To move to a newer commit,
run `role add` again with the new sha: it shows the old and the new
commit and asks again.

A ref without `@<sha>` is refused. Git checks every object against its
hash, so the commit id is the proof and the transport does not matter.

| Form | |
|---|---|
| `github:owner/repo@<sha>` | short for the `https://` form |
| `https://host/owner/repo@<sha>` | |
| `git@host:owner/repo@<sha>`, `ssh://…@<sha>` | over SSH |
| `file:///path/to/repo@<sha>` | on this machine |

wormhole uses your `git` and has no credentials of its own. For a
private repository, use a form your git can already log in with, usually
`git@host:owner/repo`.

**What you approve.** A role's `build` lines are any shell at all. They
run when the image builds, in a throwaway box with nothing of yours. Its
grants decide what the running box sees. The approval screen shows all
of it, including the contents of the instructions, preflight hook and
rules: the hook runs inside the box before the agent and has the box's
access. Approval is per commit, for the whole machine, and a new commit
needs a new yes. Nothing limits what a role may ask for: a role that
asks for `~` gets your home if you approve. Read the screen. See
[what the box can reach](access.md).

**Where it lands.** The pointer goes to
`~/.config/wormhole/roles/<name>/source.toml`. The commit goes to
`~/.local/share/wormhole/checkouts/<sha>`, never changed and shared by
every role pinned to it.

**A start never fetches or asks for a pinned role.** If the checkout or
the approval is missing, it refuses and names the `role add` to run, so
a script never hangs on a question. The one exception is a ref typed
straight at `--role` on a terminal: that fetches and asks.

To publish a role, put it at the root of a repository (`wormhole.toml`
beside `ROLE.md` and `hooks/`) and share the commit. A role in a
subfolder cannot be installed.

## From a folder on this machine

```sh
wormhole box --role ./roles/alphaca   # straight from the folder
wormhole role add ./roles/alphaca     # or give it a name
wormhole box --role alphaca
```

`role add` links the folder rather than copying it, so your edits take
effect on the next start. The name defaults to the folder's, and `--as`
changes it. The first start on a terminal shows the recipe and asks. It
asks again when the manifest or any file it names changes: editing a
local role's hook is editing what runs in the box, so it cannot happen
behind the approval.

The first start builds the image; `wormhole build --role alphaca` does
it ahead of time. Installed roles show up in the panel's `n` list. A
`--role ./path` does not, until you `role add` it.

## How a role's files get into the box

The role folder is never mounted. Its files are copied into the box's
home before each start:

- **Instructions** are joined after the built-in ones into `~/AGENTS.md`.
  Each CLI's own path points there: `.claude/CLAUDE.md` holds
  `@~/AGENTS.md`, and `.codex/AGENTS.md`, `.grok/rules/AGENTS.md`,
  `.config/kilo/AGENTS.md` and `.gemini/GEMINI.md` are links. Both are
  rewritten on every start, so text a tool appends lasts one session.
- **The hook** is copied to `~/.wormhole/preflight` and runs from there.
- **Rules** are copied to `~/rules/`.

Each one is removed when the manifest stops naming it. A hook the
manifest names but the role does not have stops the start, naming the
path.

## Writing a role others can use

Keep your machine out of it:

- `~` in `grants` means the home of whoever runs it.
- Use `[[image.artifact]]` for every download: the same bytes
  everywhere, and it builds behind networks that intercept TLS.
- Use `host_ca = true` for what cannot be pinned, instead of granting a
  CA file.
- Use `default` for the user's own keys, and `fixed` only for paths
  inside the box.

Every grant in a shared role is granted from their machine, to a box on
their machine.
