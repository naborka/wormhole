# What the box can reach

The rule is default deny. The agent inside a box gets exactly what the
manifest names, and the panel's preview screen shows all of it before a
box starts. This page is what each line of that preview actually means,
including the one thing a mount plan cannot show.

## The boundary

A box is user, mount, UTS and PID namespaces. No network namespace: the
box is on the host's network, which is the one thing here that is not
default deny. See [what it can dial](#what-it-can-dial). Inside:

- **Root filesystem**: a writable, throwaway copy of the image. Deleted
  on exit; nothing the agent does survives into the next box or back into
  the image. With `[runtime] rootfs = "readonly"` the image is bound
  read-only instead of copied and cannot be written at all, which is
  stricter, not looser.
- **Workspace**: read-write, at its real host path. This is the point of
  the tool: the agent works on your code. Files it writes belong to you,
  because the box's uid is yours.
- **Grants**: each named host path, bound at its host path. A grant must
  be the real path: symlinks are refused (a symlink could quietly retarget
  what you granted), `..` is refused, overlap with the workspace is
  refused.
- **Home**: a kept directory per box under
  `~/.local/share/wormhole/homes/`, mounted as the box's `$HOME`. Logins
  and history survive between boxes. Wormhole also writes into it: the
  agent's instructions, the preflight hook, the rule files, the agent's
  first-run answers and, only in the `credentials` mode you named, your
  login. See [credentials](credentials.md). The home is the agent's, so
  every such write goes through a directory handle the kernel keeps
  inside it: a link the agent planted there cannot lead a start to
  another file on the host. Nothing wormhole decides by lives there:
  which workspaces a box ran in, its role and its name are kept host-side,
  beside its claim, where the agent cannot rewrite them.
- **Other workspaces' traces, in a shared box**: a box that has run in
  several workspaces keeps one home for all of them. Its agent can read
  what the others left there: transcripts, memory, the settings and hooks
  a session wrote, `~/.cargo`, the login. An injection in one project
  reaches the next project's session the same way. Only a role with
  `resume = "anywhere"`, or a box you name with `--id` in a new
  workspace, is shared; a box that has been fed something hostile is
  reset (`wormhole reset`), not trusted. See
  [boxes](boxes.md#one-box-many-workspaces).
- **Environment**: only declared variables, plus a `PATH` of the box's
  own: `~/.local/bin` first, the image's directories after. A login shell
  (`sh -lc`, which hooks and codex use) is told the same through
  `/etc/profile.d/00-wormhole.sh`, so `/etc/profile` cannot reset it. An
  undeclared host variable never reaches the box.
- **DNS**: the manifest's named resolver, or the host's own
  `/etc/resolv.conf` bound read-only.

Five things hold that are not mounts, and none of them can be turned off:

- **No capability, and none regainable.** The box starts with an empty
  capability bounding set and `no_new_privs`. Nothing in it can regain a
  capability or raise privilege through any `execve`: a setuid binary in
  the image is just a file.
- **A seccomp filter shrinks the kernel surface.** The one thing that
  could hand the capabilities back is a *new* user namespace, which starts
  with a full set again, so the filter denies `unshare`, `setns` and
  `clone3`, and `clone` when it asks for any namespace. It also denies the
  syscalls with the worst container-escape record: `io_uring` (60% of the
  kernel exploits in Google's kCTF programme), the kernel keyring, BPF,
  `kexec` and module loading. Every x32 call is denied, so a denied call
  cannot be reached under its x32 number. Two terminal requests,
  `TIOCSTI` and `TIOCLINUX`, are denied: they would let the box type into
  the terminal it was started from, and so into your shell. Each returns
  "not supported", so an ordinary tool
  that probes for one simply does without it, while the box keeps `fork`,
  threads and everything a build needs. This is the box's answer to the
  one weakness it cannot fully close, a shared host kernel, and it is
  proven from inside a running box. The build box is
  left unfiltered on purpose: it installs packages as root, holds nothing
  of yours, and is thrown away.
  A tool whose own sandbox needs user namespaces (Chromium, and things
  built on it) runs with that sandbox off in the box (`--no-sandbox`);
  the box is the sandbox.
- **The box checks its own mounts.** After pivoting, PID 1 reads its own
  `/proc/self/mountinfo` and refuses to start if any read-write mount is
  not in the plan. The plan being exhaustively tested was never proof that
  the box ran behind it; this is.
- **The box checks its own capabilities.** After dropping them it reads its
  own `/proc/self/status` and refuses if any is left, or if the status
  does not say.
- **One process per box.** An `flock` the kernel holds for the process's
  whole life, so the same box can never be started twice into one home. A
  box killed at any point leaves nothing stale behind and nothing a second
  start can mistake for free. The box's own PID 1 dies with the `wormhole`
  that launched it, so closing the terminal takes the agent down rather
  than leaving it running detached over your workspace. A workspace may
  hold as many *different* boxes as you make: see [boxes](boxes.md).

An attach session, a second terminal into a running box, is narrowed
the same way the first is: the empty capability set, `no_new_privs` and
the seccomp filter all apply to it too, so there is no weaker way into
the box than the one it started with.

## What it can dial

Anything the host can. The box shares the host's network: every route,
every resolver the host reaches. Nothing in wormhole filters a
connection, and nothing pretends to. The line that holds is the
filesystem one above, what the box can *read* and *write* of your
machine, plus what it logs in as, which is the next section.

Abstract-namespace UNIX sockets belong to the network namespace, and the
box shares the host's, so a host service listening on one, an X11
display, a D-Bus bus, is reachable from the box the same way a TCP port
is. This is the same open-network posture, not a separate hole: the
services that gate on their own credential (X11 wants its cookie, which
is a file the box does not have) stay shut, and anything that must be
unreachable belongs behind that gate or off the host, exactly as for any
other agent you run un-sandboxed on your network.

What has no gate of its own is a way out of every box. Two met in
practice: moshi-hook's gateway on `127.0.0.1:24543`, which obeys whoever
reaches it and can type into any tmux pane, and Tailscale SSH, which lets
any process on a tailnet device log in where the policy allows, with no
key. Keep both off a host that runs boxes; [From your phone](remote.md)
reaches every box without either.

Every launch prints what it got beyond the baseline: the workspace, the
host's own resolver, a copied root:

```
dns: 1.1.1.1 · grants: 1
```

A start that got nothing beyond the baseline prints no such line, so a
line on the screen always means something was handed over. It is the
last thing printed before the agent takes the terminal. The grant count
includes every host path bound in, a `[access] grants` entry, the CA
bundle `host_ca` mounts, and a shared credential file, so a login handed
over never goes uncounted.

## What it can use of the machine

`[limits]` caps cpu, memory and process count. The box runs in a scope
of your own systemd, made with `systemd-run --user`, which holds the
caps. Absent means the kernel's default, which is no limit. A limit that cannot be
applied stops the box rather than being skipped, because a manifest that
asked for a ceiling and silently got none is the failure the limit exists
to prevent. The box starts inside its limits, so nothing it forks runs
outside them. Disk use is not limited.

## What it changed

The workspace is the box's whole remaining local blast radius, and it is
a live read-write mount: `rm -rf` and `git reset --hard` reach your real
tree. Keep it under version control and commit before you hand it over.

## TLS trust and `host_ca`

The image's CA store decides which TLS the box believes. On networks that
intercept TLS with their own CA (Cloudflare WARP, a corporate proxy) the
box's fresh store refuses the interception certificate, correctly, and
tools like `cargo` cannot reach their registries.

**The better answer is not to open the connection.** Anything a recipe can
name by URL and digest belongs in
[`[[image.artifact]]`](manifest.md#imageartifact-fetched-on-the-host-proved-by-digest):
wormhole fetches it on the host, where your trust store already works, and
the build box reads bytes it never had to verify. A build that pins all
its fetches has no TLS to intercept. What follows is for what is left:
the toolchain `rustup` fetches for itself, whatever `cargo` reaches at run
time.

`[access] host_ca = true` mounts the host's CA bundle read-only over the
box's store, at `/etc/ssl/certs/ca-certificates.crt`. Wormhole finds the
bundle wherever the distro keeps it, resolves symlinks to the real file,
and prints what it trusted. The trade is the same one the host already
made: the middlebox can read and, in principle, alter the box's TLS
traffic to intercepted hosts.

It **adds** the host's roots rather than replacing the image's. OpenSSL
reads `SSL_CERT_DIR`, which defaults to the image's own
`/etc/ssl/certs`, whose hash links verify on their own, as well as the
bundle, and trusts the union. Wormhole deliberately does not set
`SSL_CERT_DIR`: naming it would drop the image's roots instead of adding
the host's to them.

### It reaches the build box too

The box that builds an image terminates its own TLS for whatever the
recipe did not pin, so `host_ca` applies to it as well as to the running
box. In the build box the bundle is bound at `/run/wormhole-ca.crt`, and
neither of the two paths it avoids is an accident:

- **Not `/etc/ssl/certs/ca-certificates.crt`.** `apk add ca-certificates`
  *writes* that path while the build is running (the file belongs to
  `ca-certificates-bundle`), so a read-only bind over it would break the
  install that needs it.
- **Not `/tmp`.** That is where artifacts land, and a recipe naming
  `into = "/tmp/wormhole-ca.crt"` would be handed your certificates where
  its own digest promised its own bytes.

`/run` is a tmpfs of wormhole's own, so the finished image does not carry
your bundle either.

### Mounting a bundle is not the same as reading one

Most TLS clients do not consult that path unless they are told to, and
several ignore the variable everyone reaches for first. Measured on the
image wormhole ships:

| Client | Reads the mounted bundle on its own? | What it does read |
|---|---|---|
| Node, **and so the agent** | no, ever | `NODE_EXTRA_CA_CERTS` |
| git | no | `GIT_SSL_CAINFO`, `http.sslCAInfo` |
| cargo | no | `CARGO_HTTP_CAINFO` |
| Python `requests` | no (it uses certifi) | `REQUESTS_CA_BUNDLE` |
| OpenSSL, Go, `rustls-native-certs` | yes | `SSL_CERT_FILE` also works |

Node ships a snapshot of the Mozilla store fixed at its release, and never
looks at the filesystem, so installing a CA on your host is invisible to
it. `SSL_CERT_FILE` does not reach it, and does not reach git either: git
sets libcurl's CA path only from its own variables, and libcurl reads no
environment at all.

So `host_ca = true` sets all of those for you, pointed at the bundle it
mounted. One declaration, one path, every client. A manifest that declares
one of those variables itself means it and wins:

```toml
[access]
host_ca = true

[env.NODE_EXTRA_CA_CERTS]
fixed = "/some/other/bundle.pem"    # this wins over the mounted one
```

### If the host bundle does not have the CA either

Nothing in the box can trust a certificate the host's *merged* bundle does
not carry. A client that writes its root somewhere else (Cloudflare's
writes `/usr/local/share/ca-certificates/managed-warp.crt`, and only when
"Install CA to system certificate store" is enabled) needs the merge to
have been run:

```sh
sudo update-ca-certificates          # Debian, Ubuntu, Alpine
sudo update-ca-trust extract         # Fedora, RHEL
```

Check what actually made it in:

```sh
grep -c CERTIFICATE /etc/ssl/certs/ca-certificates.crt
```

## What a credential really carries

A login is a file, but what the file *unlocks* travels with it. The
canonical example: `credentials = "copy"` or `"share"` gives the boxed
Claude Code your claude.ai login, and everything attached to that
account.

That includes hosted MCP connectors (Atlassian JIRA and Confluence,
Slack, Gmail, Google Drive, ...). Ask the boxed agent whether it can reach
JIRA and it truthfully answers yes. No JIRA traffic crosses the box
boundary: the agent asks Anthropic's servers, and the connector runs
server-side against the account's authorization. The mount plan cannot
see or stop it, because from the box it is just the same API endpoint the
agent already needs for inference.

So read a handed-over login as: **the box may act as this account**,
with every capability the account has, wherever that capability actually
executes. The preview shows the mode; the account's connector list lives
outside wormhole's sight. If a box must not reach JIRA, the account you
hand it must not have JIRA attached: log in inside the box with a
separate account (`credentials = "none"`), or detach connectors from the
one you copy or share.

The same reading applies to any grant: `~/.ssh` is not a directory, it
is every host those keys open.
