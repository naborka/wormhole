# wormhole: concept

Why wormhole is built the way it is: the threat model, the design choices
and the risks it accepts. Each other kind of fact has one home:

- Commands and flags: `wormhole help`.
- How to use it: the guide under `docs/src/guide/`.
- The words: `CONTEXT.md`.
- What is open: `STATUS.md`.
- What changed: `CHANGELOG.md`.

## 1. Threat model

**The agent is assumed hostile.** Not careless: hostile. A file it reads, a
poisoned dependency or an issue body can turn it into an attacker holding
your shell. So wormhole assumes it will try to read your tokens, send them
out and escape.

Three things follow.

1. **Most of the protection is the filesystem.** Your other files are safe
   because they do not exist in the box. Your logins are safe because none
   is handed over unless you say so.
2. **The boundary adds one thing: distance from the host kernel.** That is
   one row of the table, and it is the weak one.
3. **The workspace is a deliberate hole.** It is a live read-write mount of
   your real tree.

| Threat | What stands against it | Strength |
|---|---|---|
| Theft of credentials you did not hand over | they are not mounted, so they do not exist in the box | strong |
| Theft of the login you did hand over | nothing. `credentials = "none"` hands over nothing | by choice |
| Sending data out, remote control | nothing. The box is on the host's network | by choice |
| Damage to remote repositories | only what the login you handed over can reach | as wide as that account |
| Host files outside the workspace | mount namespace: unmounted paths do not exist | strong |
| A start led onto the host by a planted link | every path in a tree the agent owns is opened through a directory handle the kernel keeps inside (`openat2`) | strong |
| Host kernel compromise | no capability, `no_new_privs`, a seccomp filter. A kernel bug reachable through an allowed syscall still wins | weak, narrowed |
| Runaway resource use | `[limits]`: caps on cpu, memory and process count, held by a scope of your systemd, only when the manifest asks | see section 7 |

## 2. The boundary

One boundary: Linux user, mount, UTS and PID namespaces, made by wormhole
itself with `unshare`, `pivot_root` and `mount`. No network namespace. No
daemon, no root, no container runtime.

Inside the namespaces the box is narrowed three ways before the agent runs:

- **No capability.** The bounding set is emptied. Nothing in the box can
  get one back.
- **`no_new_privs`.** No `execve` raises privilege. A setuid binary in the
  image is only a file.
- **A seccomp filter.** A new user namespace would start with every
  capability again, so the filter denies `unshare`, `setns`, `clone3`, and
  `clone` with a namespace flag. It also denies `io_uring`, the kernel
  keyring, BPF, `perf_event_open`, `userfaultfd`, `kexec`, module loading
  and `open_by_handle_at`. Every x32 call is denied, because an x32 number
  would slip past a filter of native numbers. Two terminal requests,
  `TIOCSTI` and `TIOCLINUX`, are denied: they type into the terminal the
  box holds, and so into the shell that started it.

The filter is a list of denials, not a list of permissions. An autonomous
agent runs builds and `git`; a filter that broke one on an unlisted syscall
would cost more than it buys. A denied call answers "not supported", so a
tool that probes for it carries on without it.

`wormhole attach` goes through the same narrowing. A second way in that was
weaker than the first would be the way an attacker takes.

The box's PID 1 dies with the `wormhole` that started it. Closing the
terminal ends the agent; it never runs on, detached, over your files.

### Where this sits

| Rung | Escape needs |
|---|---|
| Rootful Docker | one kernel bug, or a runtime bug |
| **wormhole: namespaces, no capability, seccomp** | **a kernel bug through a syscall the filter allows** |
| gVisor | a Sentry escape, then a kernel bug. Slow syscalls, costly for builds |
| MicroVM with its own kernel | a hypervisor escape |

wormhole is weaker than a MicroVM and says so. A guest kernel is the only
thing that would close the kernel row. It is not built and not planned: it
is a different program, with a hypervisor, a guest image and a file server
between guest and host.

## 3. What the box contains

**Default deny.** A path exists in the box only if this table names it.

| Path | Mode | From |
|---|---|---|
| the workspace, at its host path | read-write | bound from the host |
| `$HOME` | read-write | the box's kept home under `~/.local/share/wormhole/homes/` |
| `/` | a writable throwaway copy of the image, or the image read-only | the built image |
| `/tmp`, `/dev/shm`, `/run` | read-write | memory, gone at exit |
| `/proc` | | the box's own processes only |
| `/dev/null`, `zero`, `full`, `random`, `urandom`, `tty`, `/dev/pts` | | six host device nodes and the box's own terminals |
| `/etc/passwd`, `/etc/group`, `/etc/hosts` | | written by wormhole: your user, `localhost`, the box's name |
| `/etc/resolv.conf` | read-only | the resolver `[access] dns` names, or the host's file |
| each grant, at its host path | read-write | `[access] grants` |
| the host CA bundle | read-only | `[access] host_ca` |
| a shared login file | read-write | `credentials = "share"` |
| everything else on the host | absent | |

The environment follows the same rule: only declared variables reach the
box.

**Why default deny.** A list of what is forbidden is never complete: a
role forbidden `~/.ssh` asks for `~`. A list of what is present is short
enough to read before every start.

**Why the workspace keeps its host path.** A path the agent prints opens in
your editor, and a stack trace names a file you have.

**Why the root is thrown away and the home is kept.** A fresh root means
the manifest always describes the box. A kept home means history, logins
and installed tools survive.

**Why starts go through a confined handle.** The home, the image and a
workspace's manifest directory belong to the agent. A symlink planted there
must not make the next start write, truncate or copy a host file. So every
such path is resolved by the kernel inside one directory, and a mount lands
on the opened mount point, not on its name.

### What a start proves

Before the agent gets the terminal, the box checks itself. Failure is
refusal, never a warning.

- It reads its own mount table and refuses any read-write mount the plan
  did not ask for.
- It reads its own status and refuses unless the capability set is proven
  empty.
- It installs the seccomp filter, or does not start.

The last line a start prints names what the box got beyond the baseline:
a named resolver, a read-only root, the count of host paths bound in.

```
dns: 1.1.1.1 · grants: 2
```

The count covers every host path: grants, the CA bundle, a shared login.
A start that got nothing extra prints no line, so a line always means
something was handed over.

## 4. Network and credentials

**The box is on the host's network.** It reaches what the host reaches and
speaks to the model API for itself.

Why: a box with no route needs a host-side proxy in front of the model
API, and that proxy breaks the agent. The agent opens several tunnels at
once and keeps one open for its whole life. It calls endpoints a proxy
cannot put a credential into. An agent that fails a few times a day is not
autonomous, and autonomy is what this tool is for. This is measured, not
guessed: `CHANGELOG.md` has the record.

So one question is left: what the box logs in as. `[access] credentials`
answers it, and `--credentials` on a start wins.

| Mode | The box gets | A refresh lands |
|---|---|---|
| `none` (default) | a clean home. `/login` inside the box | in the box |
| `copy` | your login files, copied in once | in the box. Your file is never written |
| `share` | your login file, bound read-write | on the host |

`share` has two limits. The refresh token rotates on every use, so two
users of one file can cancel each other; the cost is one `/login`. And a
bound file cannot be replaced by a rename, so an agent that saves a login
that way cannot share one. Such a start is refused before the box runs.

**Images are built in a throwaway box, never on the host.** Install scripts
run as root over a tree that holds only the image: no workspace, no home,
no grants, an empty environment. Anything a recipe can pin is an
`[[image.artifact]]`: fetched on the host, proved by its digest, handed to
the build read-only. A digest that does not match stops the build.

## 5. One manifest

`wormhole.toml` is the whole recipe for a box: image, agent, access,
environment. A workspace has one. A role has one. They are the same file.

**Why one.** A person can read one file and know everything the box gets.
The panel's preview shows that same file, whole, before a start. An unknown
key is refused, so a typo never becomes a quiet default.

**wormhole carries agent setup, it does not model it.** Skills, MCP servers
and plugins belong to each vendor CLI and change with it. A role ships an
instructions file, a preflight hook and rule files. The hook calls each
CLI's own commands, so wormhole never lags behind a CLI it does not
control.

**A role is where it comes from.** A local role is its directory; a name
for it is a link, never a copy. A fetched role is a repository, pinned to a
commit. `git` checks every object against its own hash, so the commit id is
the proof and the transport is trusted for nothing.

**A fetched role is approved before it runs.** `wormhole role add` shows
the whole recipe, build lines included, and asks. Approval is per commit
and host-wide. Fetching and asking happen at install, never at launch: a
scripted start must not wait on a question nobody sees.

**A recipe on this machine is approved by its text.** The workspace's own
`wormhole.toml` sits where the box can write it, and a role kept in a
directory can change at any time. So what is approved is the manifest as
it reads, by digest: the first start shows what it grants and asks, and a
manifest that changes by one byte is asked about again. Off a terminal an
unapproved recipe is refused. `wormhole init` approves the recipe it
writes, and the panel's preview screen is the same approval.

## 6. Boxes

A box is a kept home with an id, and the sandbox that runs from it. A
workspace holds as many as you make.

**One process per box.** Two starts into one home would be two agents
writing one history and one config. The claim is a lock the kernel holds
for the life of the process, so it is never stale. Every command that
touches a home takes the claim first.

**The record lives outside the home.** Which workspaces a box ran in, its
role and its name are kept on the host side. A record the agent could
rewrite would let it choose what the next start mounts.

**A failed start leaves a box.** The record is written before the home, so
a start that fails is a box the next start resumes.

**`gc` removes only what it can prove.** A home holds an agent's history
and an image takes long to rebuild. So what cannot be proven dead is
reported and kept, and nothing is removed without the claim that guards it.

## 7. What wormhole does not protect

Accepted risks, said plainly.

1. **Your working tree.** `rm -rf` and `git reset --hard` reach your real
   repository. Only work that is committed and pushed has a copy. Version
   control is the undo point.
2. **Data leaving.** There is no network policy: no allowlist, no proxy.
   The box reaches every host and every local service the host reaches.
3. **The login you handed over.** The box acts as that account, with
   everything the account can do. Hosted connectors run on the provider's
   side and never cross the box. wormhole cannot take a login back: revoke
   it at the provider.
4. **The host kernel.** A kernel bug reachable through an allowed syscall
   defeats the box.
5. **The files a manifest names.** The manifest's own text is approved
   before it runs (section 5), but the instructions, the preflight hook
   and the rules it names are read fresh at every start, and in a
   workspace the box can rewrite them. They run and are read inside the
   box only, so they cannot widen what the box is handed.
6. **What a role asks for.** Nothing bounds it. A grant is checked for
   shape only: absolute, no `..`, no symlink, no overlap with the
   workspace. A role that asks for `~` gets your home, read-write, once you
   approve it. The approval screen is the whole defence.
7. **`[limits]` needs systemd, and is unproven against a real one.** A
   limited box runs in a scope made by `systemd-run --user`. The kernel
   lets a cgroup limit its children only when it holds no process itself,
   and wormhole's own always holds wormhole, so wormhole cannot make that
   place by hand. A host with no systemd user session refuses the start;
   a limit is never skipped in silence. The tests prove wormhole asks for
   the scope correctly. None runs under a real systemd. Disk use has no
   limit at all.
8. **Boxes that share.** Two boxes on one tree overwrite each other's
   uncommitted edits. A box shared by several workspaces lets an agent in
   one read what the others left in its home.
9. **A grant cannot be taken back from a running box.** Stop the box.

## 8. Two crates

`wormhole-core` decides and touches nothing: no syscall, no file, no
network. `wormhole` carries the decisions out. So every decision is tested
without a kernel, and a test keeps the core free of OS dependencies. If a
test needs a real kernel, the logic under test is in the wrong crate.

## 9. Lessons that still decide things

- **A sandbox inside a container runtime is weaker, not stronger.** Inner
  container, outer container and host share one kernel, and a mounted
  Docker socket is host root. A default Docker container also refuses
  `unshare(CLONE_NEWUSER)`, so making boxes there means loosening it. This
  is why wormhole owns its namespaces, and why it cannot start a box from
  inside such a container.
- **Every unpinned input makes two builds differ.** A real role with a
  floating base tag and unpinned installs gave a different box a week
  later, and nothing recorded which. Hence the base by digest, artifacts by
  digest, and an image named by a digest of `[image]`.
- **A rotating refresh token has one writer.** Measured against the real
  token endpoint. It is why `share` warns about a race and `copy` exists.
- **A guest kernel brings a hole of its own.** libkrun's file server
  trusts the file names the guest sends (its issue 329), which lets a guest
  write host files. A bind mount into a namespace has no such server in the
  path.
