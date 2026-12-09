# The manifest

`wormhole.toml` is the whole recipe for a box. Anything wormhole does not
understand is an error, never a guess: an unknown key, another version, a
bad digest, an unknown agent.

## Shape

```toml
version = 1
name = "Alphaca"   # optional; what `wormhole ps` calls the box

[image]            # what gets built
[agent]            # what runs
[access]           # what the box can reach
[runtime]          # how the box is made
[limits]           # how much of the machine it may use
[env.NAME]         # one table per environment variable
```

Put `version` and `name` above the first table. TOML reads a key below a
header as part of that table, and the misplaced key is refused by name.

### A manifest that names a role

A workspace can use a [role](roles.md) instead of a recipe of its own:

```toml
version = 1
role = "github:you/alphaca-java@<40 hex characters>"
```

That is the whole file. `role` beside `[image]` is refused, and `--role`
on the command line wins over it.

## `[image]`

The digest of this table names the image. Change a line here and the
next start rebuilds. Change anything else and it does not.

```toml
[image]
base = "https://archive.archlinux.org/iso/2026.11.01/archlinux-bootstrap-2026.11.01-x86_64.tar.zst"
base_sha256 = "<64 lowercase hex>"
package_sources = ["https://archive.archlinux.org/repos/2026/11/25/$repo/os/$arch"]
package_caches = ["https://geo.mirror.pkgbuild.com/$repo/os/$arch"]
packages = ["base", "nodejs", "npm", "git"]
build = ["npm install -g --offline /tmp/claude-code.tgz"]

[[image.artifact]]
url = "https://registry.npmjs.org/@anthropic-ai/claude-code/-/claude-code-2.1.246.tgz"
sha256 = "<64 lowercase hex>"
into = "/tmp/claude-code.tgz"
```

| Key | Meaning |
|---|---|
| `base` | URL of the root filesystem tarball. `file://` works. Arch's bootstrap keeps its root in `root.x86_64`; wormhole takes that folder as the root |
| `base_sha256` | Its digest, 64 lowercase hex, checked before anything is unpacked |
| `package_sources` | pacman `Server` lines, written to `/etc/pacman.d/mirrorlist`. Each names `$repo`, which pacman fills in |
| `package_caches` | pacman `CacheServer` lines: live mirrors asked first for each package and never for the list of packages. Needs `package_sources` |
| `packages` | Installed with pacman, once, at build time, after every package already there is moved to what `package_sources` serve |
| `build` | Shell lines run as root after the packages, in order. Each is printed before it runs, so the last one shown is the one that failed |
| `[[image.artifact]]` | Files fetched on your machine and checked by digest |

An image that installs anything with pacman also gets `base` and
`openssh`, whether or not `packages` names them: `base` turns the
bootstrap into a working system, and `openssh` is the client a box's
SSH grants need. Naming either is harmless; it is installed once.

For a real base and digest, run `wormhole init`.

A build whose packages leave the CA store empty is refused. A package
can fail to write it without saying so, and every later `https` fetch
would then fail with no clue why.

### One day pins every package

The [Arch Linux Archive](https://archive.archlinux.org) keeps the
repositories as they stood on every day. A source that names a day,
like `repos/2026/11/25/`, serves the same versions forever, so the
packages are the same on every machine and every rebuild. The build
moves the bootstrap's own packages to that day too.

The archive is one server, and a whole image from it alone stalls. So
`package_caches` names live mirrors: pacman asks them first for each
package, but takes the list of packages only from `package_sources`.
The day still decides every version, a package is checked against that
day's list whichever server sent it, and a version a mirror no longer
holds comes from the archive. A live mirror as a source would mix days.
The shipped recipes also name Arch's own copy of the archive,
`umea.archive.pkgbuild.com`, as a second source for the list.

To update, move the date and run `wormhole build`; the diff of
`wormhole.toml` is the whole change. The archive serves only `https`,
so on a network that intercepts TLS, set
[`host_ca`](access.md#tls-and-host_ca).

### `[[image.artifact]]`

| Key | Meaning |
|---|---|
| `url` | Any URL `curl` can fetch, `file://` included |
| `sha256` | Its digest. A mismatch stops the build |
| `into` | Where the file appears in the build box. Must be under `/tmp` |

wormhole fetches the file, not the box. Your machine's resolver, proxy
and trust store already work there, and the digest means nobody can swap
the bytes. A build that fetches everything this way opens no TLS
connection, so a network that intercepts TLS (Cloudflare WARP, a
corporate proxy) has nothing to break.

Each of these is enforced:

- `into` is under `/tmp`, so the image keeps what the file did, not the
  file.
- The file is read-only, with no execute bit. To run it, copy it and
  `chmod +x` the copy.
- An artifact needs a `build` line to use it.
- Artifact tables come after the plain `[image]` keys. Otherwise TOML
  reads those keys as part of the artifact.

Files are cached by digest, so two recipes naming the same bytes share
one copy. What a recipe cannot pin, such as what `rustup` fetches for
itself, still uses TLS in the build box. That is what
[`host_ca`](access.md#tls-and-host_ca) is for.

## `[agent]`

```toml
[agent]
run = "claude"              # or ["claude", "codex", "grok", "kilo", "gemini", "agy"]
instructions = "ROLE.md"
preflight = "hooks/preflight.sh"
rules = "rules"
resume = "anywhere"
```

| Key | Meaning |
|---|---|
| `run` | `claude`, `codex`, `grok`, `kilo`, `gemini`, `agy`, or a list of them. With a list, a terminal asks which, or `--run` picks. Each one is its own box |
| `model` | Handed over the way the product reads it: `ANTHROPIC_MODEL` for claude, `GROK_DEFAULT_MODEL` for grok, `GEMINI_MODEL` for gemini, the `model` key in `.codex/config.toml` for codex, in `.config/kilo/kilo.json` as `provider/model` for kilo, and in `.gemini/antigravity-cli/settings.json` for agy. Only with a single `run` |
| `instructions` | A file beside the manifest, added after the built-in instructions, so it wins where they disagree |
| `preflight` | A script beside the manifest, run in the box before the agent, with `WORMHOLE_RUN` set to the product. A failing hook stops the box. See [the hook](roles.md#the-hook-skills-mcp-plugins) |
| `rules` | A folder beside the manifest. Its files land in `~/rules/`, fresh on every start, and are read only when the instructions point at them. See [rules](roles.md#rules-the-agent-reads-on-demand) |
| `resume` | `"here"` (default): a bare start resumes a box that ran in this workspace. `"anywhere"`: one from any workspace. Only a role can say `"anywhere"`. See [one box, many workspaces](boxes.md#one-box-many-workspaces) |

### What every box answers for its agent

The box is the sandbox, so every permission, trust and sandbox question
the CLI would stop to ask is answered before it starts. There is nothing
to write.

| Product | Written into the home | Set in the box |
|---|---|---|
| `claude` | `.claude.json`: onboarding, workspace trust, the bypass warning, `CLAUDE.md` imports from outside the workspace, the cost notice, the auto mode and effort offers. `.claude/settings.json`: `skipDangerousModePermissionPrompt`, `permissions.defaultMode = "bypassPermissions"`, `enableAllProjectMcpServers`, `switchModelsOnFlag = false`, `preferredNotifChannel = "terminal_bell"` | `CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK=1`, `CLAUDE_CODE_RETRY_WATCHDOG=1`, `IS_SANDBOX=1`, `CLAUDE_CODE_SANDBOXED=1` |
| `codex` | `.codex/config.toml`: workspace trust, `approval_policy = "never"`, `sandbox_mode = "danger-full-access"`, `web_search = "live"`, no model nudge near the rate limit, `tui.notification_condition = "always"` | |
| `grok` | `.grok/config.toml`: `ui.permission_mode = "always-approve"`, `features.web_fetch = true` | `GROK_FOLDER_TRUST=0` |
| `kilo` | `.config/kilo/kilo.json`, made before kilo first runs; only the manifest's `model` goes in | `KILO_PERMISSION={"*":{"*":"allow"}}` |
| `gemini` | `.gemini/settings.json`: `general.enableNotifications = true`, `general.notificationMethod = "bell"` | `GEMINI_CLI_TRUST_WORKSPACE=true` |

These are merged into the agent's own files, never over the rest, and in
the agent's own order. They are written again on every start, so a mode
switched in one session does not stick. `theme`, `switchModelsOnFlag`,
`preferredNotifChannel`, `notification_condition` and gemini's two are
written only when the file has no value yet. Those make Claude, Codex
and Gemini ring the terminal bell when they need you.

Gemini takes "ask nothing" only from its `--yolo` flag: no setting or
variable gives it. The box starts it with the flag, but a `gemini` you
type in `wormhole attach` asks unless you add `--yolo`.

With `CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK`, a message Anthropic's
safeguards flag ends its turn instead of moving the box to an older
model. To undo any variable in the last column, declare it:

```toml
[env.CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK]
fixed = ""
```

## `[access]`

```toml
[access]
credentials = "none"       # or "copy", "share"
dns = "1.1.1.1"            # absent: your machine's resolver
host_ca = false
# grants = ["~/some/path"] # read-only, only when you mean it
# writable = [".git"]       # read-write

# [access.ssh]             # git over ssh, the key kept on your machine
# key = "~/.ssh/id_ed25519"
# hosts = ["github.com"]
```

| Key | Meaning |
|---|---|
| `grants` | Host paths the box may read, at their real paths. `~` is your home; a relative path is in the workspace. Symlinks, `..` and a path holding the workspace are refused |
| `writable` | The same, read-write. `".git"` lets the agent commit; the workspace's `.git` is read-only otherwise |
| `credentials` | `"none"` (default), `"copy"` or `"share"`. See [credentials](credentials.md) |
| `network` | `"own"` (default): the internet through pasta, nothing of your machine. `"host"`: your machine's network, every service on it in reach |
| `dns` | The resolver for the box and the build. Absent: your machine's resolver, through pasta, or its `/etc/resolv.conf` with `network = "host"` |
| `ssh` | A key the box signs in with, through an ssh-agent of its own. `hosts` lists the only servers it signs for. See [SSH keys](access.md#ssh-keys) |
| `host_ca` | Adds your machine's CA bundle to what the box trusts, and points every TLS client at it. The build box too. See [TLS](access.md#tls-and-host_ca) |

Beyond `network`, nothing filters connections. `[access]` decides what
of yours the box can read and which login it uses. With no
`[access]` table it gets no login and nothing beyond the workspace.

A machine with no `/etc/resolv.conf` and no `dns` line is refused, since
every lookup in the box would fail.

## `[runtime]`

`rootfs = "copy"`, the default, gives each start a `cp --reflink` copy
of the image, deleted on exit. It is free on Btrfs and XFS, and a full
copy on ext4.

`rootfs = "readonly"` makes no copy. The image is mounted read-only, with
`/etc` and `/var` writable in memory. Starts are faster, but nothing can
be installed with `pacman` while the box runs.

## `[limits]`

```toml
[limits]
cpu = "1.5"      # cores' worth of time, not pinning
memory = "512M"  # or "2G", or bytes
pids = 256       # stops a fork bomb
```

The box runs in a `systemd-run --user` scope that holds these limits. A
bad value is refused before anything runs, and a limit that cannot be
applied stops the box. It needs a systemd user session; `wormhole
doctor` says whether you have one.

## `[env.NAME]`

Only declared variables reach the box: here, or with `--env` (see
[the environment](boxes.md#the-environment)). `HOME`, `HOSTNAME` and
`PATH` belong to the box and cannot be declared. Its `PATH` puts
`~/.local/bin` first.

```toml
[env.ANTHROPIC_API_KEY]
default = ""          # your value if you have one, else empty

[env.SHELL]
fixed = "/bin/bash"   # yours is ignored
```

Use `default` for things about you, like keys and tokens. Use `fixed`
for things about the box: your `SHELL` is a path the box does not have.

`ask = true` asks once, ever. The first start that needs the value
prompts for it, masked, and keeps it in `~/.config/wormhole/secrets.toml`
(mode 0600) for every box that declares the same name. With no
terminal, the start names the missing variable, points at `wormhole
secret set NAME`, and goes on without it. An asked value is masked on
every screen and never comes from a manifest, so a fetched role cannot
carry one. `ask` beside `fixed` or `default` is refused.

```toml
[env.CONTEXT7_API_KEY]
ask = true
```

Your terminal is declared for you. On every start and attach, wormhole
copies your terminal's description into the box's home, so your real
`TERM` works inside. With nothing to copy, the box gets
`xterm-256color`. `COLORTERM`, `TERM_PROGRAM` and `TERM_PROGRAM_VERSION`
come across too. Declaring any of them yourself wins.

## `version`

It must be `1`. Anything else is refused by name:

```
wormhole: this wormhole reads manifest version 1, not "v1alpha1"
```

That is what the key is for. Without it, a renamed key would show up as
a pile of unknown-key errors instead of "your wormhole is too old".

## Builds and caches

`wormhole build` hashes `[image]` and stops if that image exists:

```
$ wormhole build
image ready: ~/.local/share/wormhole/images/8f3c…
```

`wormhole box` builds the same way when it needs to. Two starts wanting
one image share it: the second waits for the first.

There are three caches, each named by what it holds:

```
~/.local/share/wormhole/bases/<sha256 of the tarball>
~/.local/share/wormhole/artifacts/<sha256 of the file>
~/.local/share/wormhole/images/<sha256 of [image]>
```

So a changed package list never fetches the base again. Editing
`[image]` builds a new image beside the old one, and `wormhole gc
--delete --unreferenced` removes the old one. See
[reclaiming](boxes.md#reclaiming).

Every start also makes the throwaway root (unless `readonly`) and copies
the instructions, hook and agent answers into the home again, so an edit
or an upgrade takes effect at once.
