# What the box can reach

Default deny: the agent gets exactly what the manifest names, and the
panel's preview shows all of it before a start. This page explains each
line, and the one thing a list of mounts cannot show.

## Inside the box

A box is user, mount, UTS, IPC, PID and network namespaces.

- **Root filesystem:** a throwaway copy of the image, deleted on exit.
  With `rootfs = "readonly"` it is the image itself, read-only.
- **Workspace:** read-write, at its real path. Files the agent writes
  are yours, because the box runs as your user.
- **`.git`:** read-only, because your own git runs the hooks and config
  in it. A box that commits needs `writable = [".git"]`, and then a hook
  it writes runs on your machine. A repository the agent creates inside
  the workspace is not protected.
- **Grants:** each named path, at its real path, read-only, or
  read-write when named in `writable`. A relative path is in the
  workspace: `grants = [".vscode"]` keeps the agent from editing it.
  Symlinks, `..` and a path holding the workspace are refused, so a
  grant is always what it looks like. Read-only covers every mount
  inside the path too. A path that gains a link between the check and
  the mount is refused, not followed.
- **Home:** the box's kept `$HOME`. wormhole writes the instructions,
  the hook, the rules, the agent's first-run answers and, only if you
  chose a credentials mode, your login. Those writes go through a folder
  handle the kernel keeps inside the home, so a link the agent planted
  cannot redirect them. What wormhole relies on, such as where the box
  ran and its role and name, lives outside the home.
- **Other workspaces' traces, in a shared box:** a box used from several
  workspaces keeps one home. Its agent can read what the others left:
  transcripts, memory, settings, `~/.cargo`, the login. Reset a box that
  has seen something hostile. See
  [one box, many workspaces](boxes.md#one-box-many-workspaces).
- **Environment:** only declared variables, plus the box's own `PATH`
  with `~/.local/bin` first. Login shells get the same `PATH` through
  `/etc/profile.d/00-wormhole.sh`.
- **DNS:** the manifest's resolver, or your `/etc/resolv.conf`,
  read-only.

Five more things always hold:

- **No capabilities, and no way back to them.** The bounding set is
  empty and `no_new_privs` is set, so a setuid file is just a file.
- **A seccomp filter.** A new user namespace would bring back every
  capability, so making one is denied (`unshare`, `setns`, `clone3`, and
  `clone` with a namespace flag). So are `io_uring`, the kernel keyring,
  BPF, `kexec`, module loading, every x32 call, and the `TIOCSTI` and
  `TIOCLINUX` terminal calls that could type into your shell. Each one
  answers "not supported", so tools that probe for it carry on. `fork`,
  threads and builds all work. The build box has no filter: it holds
  nothing of yours and is thrown away. A tool with its own namespace
  sandbox, like Chromium, needs `--no-sandbox` in the box. The box is
  the sandbox.
- **The box checks its own mounts.** Its first process reads
  `/proc/self/mountinfo` and refuses to start if any read-write mount is
  not in the plan.
- **The box checks its own privileges.** It reads `/proc/self/status`
  and refuses if any capability is left or `no_new_privs` is off.
- **One process per box,** held by a kernel lock. The box dies with the
  `wormhole` that started it, so closing the terminal stops the agent.

`wormhole attach` gets the same treatment: no capabilities,
`no_new_privs`, seccomp, Landlock.

## What it can connect to

The internet, through pasta, and nothing of your machine. The box's
`127.0.0.1` is its own, routes to your machine's addresses (LAN, Docker,
VPN) and to cloud metadata are refused, and no port of the box opens on
your machine. Nothing else is filtered: the rest of your LAN and VPN
stays in reach.

`[access] network = "host"` puts the box on your machine's network:
every service it runs is in reach, `127.0.0.1` included. Abstract UNIX
sockets, like an X11 display or a D-Bus bus, belong to a network, so
there only Landlock keeps the box from them. It needs Linux 6.12;
`wormhole doctor` says whether yours has it.

A service with no check at all is a way out of a box that reaches it.
Keep two off a machine that runs boxes: moshi-hook's gateway on
`127.0.0.1:24543`, which obeys anyone and can type into any tmux pane
(a box with `network = "host"` reaches it), and Tailscale SSH, which
lets any process on a tailnet device log in without a key (every box
reaches the other devices).
[From your phone](remote.md) works without either.

The last line of every start lists what the box got beyond the
baseline:

```
dns: 1.1.1.1 · grants: 1
```

No line means nothing extra. `grants` counts every host path: grants,
the `host_ca` bundle, a shared login file.

## How much of the machine it can use

`[limits]` caps CPU, memory and process count, held by a `systemd-run
--user` scope. Without it there is no limit. A limit that cannot be
applied stops the box. Disk use is not limited.

## What it can damage

Your workspace. It is a live read-write mount, so `rm -rf` and `git
reset --hard` hit your real files. Commit before you hand it over.

## TLS and `host_ca`

On a network that intercepts TLS with its own CA (Cloudflare WARP, a
corporate proxy), the box's fresh CA store rightly refuses the
interception certificate, and tools like `cargo` cannot reach their
registries.

The first choice is not to open the connection at all. Anything a recipe
can name by URL and digest belongs in
[`[[image.artifact]]`](manifest.md#imageartifact), which wormhole
fetches on your machine. `host_ca` is for the rest, like what `rustup`
or `cargo` fetch for themselves.

`host_ca = true` mounts your machine's CA bundle read-only at
`/etc/ssl/certs/ca-certificates.crt` in the box. wormhole finds the
bundle wherever your distro keeps it. Your roots are added to the
image's, not swapped in for them. The trade-off is the one your machine
already made: the middlebox can read the box's TLS traffic.

In the build box the bundle sits at `/run/wormhole-ca.crt` instead.
Installing `ca-certificates` writes the usual path during the build, and
`/tmp` is where artifacts go. `/run` is wormhole's own memory folder, so
the image does not keep your bundle.
pacman reads neither that file nor the variables below, so the bundle
joins the build's own trust store while pacman downloads, and leaves it
before the recipe's `build` lines run.

Most TLS clients ignore that file unless told about it:

| Client | Reads the bundle on its own? | Reads |
|---|---|---|
| Node, and so the agent | never | `NODE_EXTRA_CA_CERTS` |
| git | no | `GIT_SSL_CAINFO` |
| cargo | no | `CARGO_HTTP_CAINFO` |
| Python `requests` | no | `REQUESTS_CA_BUNDLE` |
| OpenSSL, Go, `rustls-native-certs` | yes | `SSL_CERT_FILE` |

`host_ca = true` sets all of these for you. A manifest that declares one
of them itself wins:

```toml
[env.NODE_EXTRA_CA_CERTS]
fixed = "/some/other/bundle.pem"
```

If your machine's bundle does not have the CA either, the box cannot
trust it. Some clients, like Cloudflare WARP, put their root somewhere
else, and you have to merge it in:

```sh
sudo update-ca-certificates   # Debian, Ubuntu, Alpine
sudo update-ca-trust extract  # Fedora, RHEL
grep -c CERTIFICATE /etc/ssl/certs/ca-certificates.crt   # check
```

## What a login really carries

A login is a file, but what it unlocks comes with it. `credentials =
"copy"` or `"share"` gives the boxed Claude Code your claude.ai login,
and everything attached to that account. That includes hosted
connectors like Jira, Slack or Google Drive. They run on Anthropic's
servers, so none of their traffic crosses the box, and no mount can see
or stop them.

So read a handed-over login as: **the box may act as this account**,
with everything the account can do. If a box must not reach Jira, do not
hand it an account that has Jira. Use `credentials = "none"` with a
separate account, or detach the connectors.

The same goes for grants. `~/.ssh` is not a folder: it is every server
those keys open. Lend a key with `[access.ssh]` instead.

## SSH keys

Manage SSH hosts dynamically from the panel (the `ssh` tab, or `s` on any box)
or with `wormhole ssh`:

- Wormhole reads your host `~/.ssh/config` (and its `Include` files) and
  resolves each selected alias with `ssh -G` on the host. Your real
  `~/.ssh/config` never enters the box.
- Inside the box, `/run/wormhole-ssh` is mounted read-only with a
  destination-constrained `ssh-agent` socket, verified `known_hosts` lines,
  public keys only (for `IdentitiesOnly yes`), and a minimal sanitized config
  containing only the hosts granted to that box (`ForwardAgent no`).
- Unknown host keys are never trusted silently. Pressing `t` on the `ssh` tab
  (or granting an untrusted host, or starting a box on a terminal) scans the
  host key, displays its SHA-256 fingerprint, and writes it to
  `~/.ssh/known_hosts` only after you confirm.
- Per-box SSH grants live in the box's host-side record and apply live to
  running boxes (new connections use the updated keys immediately; existing
  sessions stay open until closed).
- Every image that installs packages carries `openssh`, so a grant works
  whatever the role's `packages` says.

You can still declare static hosts in a manifest if desired (`key` is optional
when `~/.ssh/config` resolves it), but host-side configuration is enough for
most roles and boxes: do not put personal hosts or key paths in a shared role.

```toml
[access.ssh]
hosts = ["github.com"]
```

Each box with granted hosts runs its own `ssh-agent` on the host with `-P none`
(loads no PKCS#11 or FIDO library) and `ssh-add -h` destination constraints per
key. It dies with the box. `ProxyJump` and `ProxyCommand` are refused.
