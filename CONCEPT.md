# wormhole: concept

Why wormhole works the way it does. Commands are in `wormhole help`,
how-to in the guide, words in `CONTEXT.md`, open work in `STATUS.md`,
history in `CHANGELOG.md`.

## The threat

Treat the agent as an attacker. One bad file, package or issue text can
turn it against you, and then it will try to steal your tokens and break
out. So wormhole gives it one folder and the login you pick. Nothing
else of your machine is there.

| Threat | What stops it | How well |
|---|---|---|
| Stealing a login you did not hand over | it is not in the box | strong |
| Stealing the login you did hand over | nothing | your choice |
| Reaching services on your machine | its own network: your `127.0.0.1` and your machine's addresses are not routed | strong; `network = "host"` opts out |
| Sending data out | nothing: the box reaches the internet | your choice |
| Reading files outside the folder | they are not mounted | strong |
| A hook or config your own git later runs | the workspace's `.git` is read-only | strong, unless the box commits |
| A planted link that leads a start onto your files | the kernel opens the agent's paths inside their folder (`openat2`) | strong |
| Escaping through the kernel | no capabilities, `no_new_privs`, seccomp | weak |
| Eating CPU, memory or processes | `[limits]`, when the manifest asks | needs systemd |

## The boundary

wormhole builds the box itself from user, mount, UTS, IPC, PID and
network namespaces. No daemon, no root, no container runtime.

Before the agent runs:

- **No capabilities.** The bounding set is emptied.
- **`no_new_privs`.** A setuid file in the image is just a file.
- **seccomp** denies making namespaces, since a new user namespace gets
  every capability back. Also `io_uring`, keyrings, BPF,
  `perf_event_open`, `userfaultfd`, `kexec`, modules,
  `open_by_handle_at`, x32 calls, and `TIOCSTI` and `TIOCLINUX`, which
  could type into your shell.
- **Landlock** stops connections to your machine's abstract sockets,
  like an X11 display or a D-Bus bus, which no mount can hide. It needs
  Linux 6.12; `wormhole doctor` says whether yours has it.
- **Inherited files close.** Whatever your shell left open does not
  reach the agent.

The build box gets the same narrowing, except that it keeps the
capabilities unpacking packages needs. Never the admin one.

The filter lists what is denied, not what is allowed: an allow list
would break builds on calls nobody thought of. A denied call answers
"not supported", so tools carry on without it.

`wormhole attach` gets the same narrowing; a weaker second door is the
one an attacker would use. The box dies with the `wormhole` that started
it, so closing the terminal stops the agent.

| Setup | An escape needs |
|---|---|
| Docker as root | one kernel or runtime bug |
| **wormhole** | **a kernel bug reachable through an allowed call** |
| gVisor | a gVisor escape, then a kernel bug. Slow for builds |
| A microVM | a hypervisor escape |

wormhole is weaker than a microVM. Only a guest kernel would close that
gap, and that is a different program. It is not planned.

## What is in the box

A path is there only if this table names it.

| Path | Mode | From |
|---|---|---|
| the workspace, at its real path | read-write | your folder |
| `$HOME` | read-write | the box's kept home |
| `/` | a throwaway copy of the image, or the image read-only | the built image |
| `/tmp`, `/dev/shm`, `/run` | read-write | memory |
| `/proc` | | the box's own processes |
| `/dev/null`, `zero`, `full`, `random`, `urandom`, `tty`, `/dev/pts` | | six devices and the box's own terminals |
| `/etc/passwd`, `group`, `hosts` | | written by wormhole |
| `/etc/resolv.conf` | read-only | `[access] dns`, or your machine's file |
| the workspace's `.git` | read-only | unless `writable` names it |
| each grant | read-only | `[access] grants` |
| each writable path | read-write | `[access] writable` |
| your CA bundle | read-only | `[access] host_ca` |
| a shared login file | read-write | `credentials = "share"` |

Environment variables work the same way: only declared ones get in.

- **Default deny**, because a list of what is forbidden is never
  complete. Block `~/.ssh` and a role asks for `~`.
- **The workspace keeps its real path**, so a path the agent prints
  opens in your editor.
- **Fresh root, kept home.** The manifest always describes the box, and
  logins, history and tools survive.
- **Confined opens.** The agent owns its home, the image and the
  manifest's folder. A link it plants there must not lead the next start
  to your files, so the kernel resolves those paths inside their folder.

A start checks itself before the agent gets the terminal, and any
failure stops it: no read-write mount the plan did not ask for, no
capability left, `no_new_privs` set, seccomp installed.

Its last line lists what the box got beyond the baseline, and is absent
when there is nothing:

```
dns: 1.1.1.1 · root: readonly · grants: 2
```

## Network and logins

The box has a network of its own. pasta gives it the internet,
connection by connection, without reading or holding anything. Its
`127.0.0.1` is its own, and routes to your machine's addresses and to
cloud metadata are refused. `network = "host"` puts a box on your
machine's network instead.

The box talks to the model service itself. A box with no internet needs
a proxy in front of that service, and real agents broke on one.
`CHANGELOG.md`, "Before 2026-09-08", has the story.

So the question is what the box logs in as. `[access] credentials` sets
it, and `--credentials` overrides it for one start.

| Mode | The box gets | A token refresh lands |
|---|---|---|
| `none` (default) | a clean home; `/login` inside | in the box |
| `copy` | your login files, copied in once | in the box |
| `share` | your login file, mounted read-write | on your machine |

`share` has two catches. A refresh token changes on every use, so two
users of one file can log each other out. And a mounted file cannot be
replaced by a rename, so an agent that saves its login that way cannot
share; wormhole refuses that start.

Images build in a throwaway box, never on your machine: no workspace, no
home, no grants, an empty environment. Downloads are `[[image.artifact]]`
entries, fetched on your machine and checked by digest.

## One manifest

`wormhole.toml` is the whole recipe: image, agent, access, environment.
A workspace and a role use the same file.

- **One file to read.** It tells you everything the box gets, and the
  panel previews it. An unknown key is an error, never a quiet default.
- **Agent setup stays with the agent.** Skills, MCP servers and plugins
  belong to each CLI. A role ships instructions, a hook and rules, and
  the hook calls the CLI's own commands. So wormhole never lags behind.
- **A role is where it comes from.** A local role is its folder. A
  remote role is a git repository pinned to a commit, and the commit id
  is the proof.
- **Nothing runs unapproved.** A pinned role is approved at `role add`,
  per commit. A recipe on this machine is approved by its exact text in
  its own file at its first start. Any change asks again, and so does
  the same text in another folder. With no terminal to ask on, the start
  is refused. This matters because the box can edit its workspace's
  `wormhole.toml`.

## Boxes

A box is a kept home with an id, plus the sandbox that runs from it.

- **One process per box.** A running box holds a kernel lock, the claim,
  that is never stale. Every command that touches a home takes it first.
- **The record lives outside the home**, so the agent cannot choose what
  the next start mounts.
- **A failed start still leaves a box** to resume.
- **`gc` deletes only what it can prove**, and only under the lock that
  guards it.

## What wormhole does not protect

1. **Your working tree.** `rm -rf` hits your real repository. Git is
   your undo.
2. **Data leaving, and the rest of your network.** No allow list, no
   proxy. The box reaches the internet, your LAN and your VPN: all but
   your machine.
3. **The login you hand over.** The box acts as that account. Revoke it
   at the provider.
4. **The host kernel.** A bug in an allowed call beats the box.
5. **Files the manifest names.** Instructions, hook and rules are read
   fresh at each start, and the box can rewrite them. They run only
   inside the box, so they cannot widen what it gets.
6. **What a role asks for.** Nothing caps it. A role that asks for `~`
   gets your home once you approve. The approval screen is the defence.
7. **`[limits]` needs a systemd user session**, and no test runs under a
   real systemd. Without one the start is refused. Disk use has no limit.
8. **Boxes that share.** Two boxes on one tree overwrite each other's
   edits. A box used from several folders lets each agent read what the
   others left.
9. **Taking a grant back.** Stop the box.
10. **Files your tools run later.** A box with `writable = [".git"]`
    can plant a git hook, and any box can make a new repository or an
    `.envrc` inside the workspace. A relative grant makes such a path
    read-only.

## Two crates

`wormhole-core` decides and touches nothing: no system calls, files or
network. `wormhole` carries the decisions out. So every decision is
tested without a kernel. If a test needs a real kernel, the logic is in
the wrong crate.

## Lessons

- **A sandbox inside a container is weaker, not stronger.** One kernel,
  and Docker blocks new user namespaces by default. That is why wormhole
  cannot start a box inside such a container.
- **Anything unpinned makes two builds differ.** Hence digests for the
  base, the artifacts and the image, and one archived day for the
  packages. Alpine keeps only the newest build of each package, so its
  packages could not be pinned at all.
- **A rotating refresh token has one writer.** That is why `copy`
  exists.
- **A guest kernel brings its own hole.** libkrun's file server trusted
  file names from the guest (its issue 329). A bind mount has no such
  server.
