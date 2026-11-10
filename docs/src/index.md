# What is wormhole

Wormhole runs a coding agent in a box. The box is built from one file,
`wormhole.toml`, and the rule is default deny: no path and no environment
variable of yours reaches the agent unless that file names it. The network
is the one exception: a box is on the host's network.

The agent runs with its permission prompts switched off, because the box,
not the prompt, is what holds the line. Inside it gets:

- a writable, throwaway copy of the built image, deleted when the box
  exits
- the workspace, read-write, at its real host path. Files it writes
  belong to you
- the granted paths, and nothing else of your disk
- only the environment variables the manifest declares
- the host's network, and the host's resolver unless `[access] dns` names
  one
- a kept `$HOME` per box, so logins and history survive between starts

It is built on user, mount, UTS and PID namespaces. No daemon, no root, no
Docker. One Rust binary.

```sh
wormhole init    # once: a working manifest in this workspace
wormhole build   # optional: build the image now, not at the first start
wormhole box     # every time: the agent, in a fresh copy of that image
wormhole         # the panel: every box, and `n` to start a new one
```

`wormhole help` is every command and flag on one page. Run `wormhole
doctor` first: it says whether this host can run boxes.

The box speaks to the model API for itself. What it logs in as is yours to
pick: `credentials = "none"`, `"copy"` or `"share"`. A start prints how
many host paths the box was handed, a shared login included.

Start with [Install](guide/install.md), then the
[Quickstart](guide/quickstart.md). The [manifest reference](guide/manifest.md)
covers every key and [Boxes](guide/boxes.md) covers running several at once.
[Roles](guide/roles.md) make a box recipe shareable across workspaces, and
[credentials](guide/credentials.md) says how the agent logs in.
[What the box can reach](guide/access.md) is the security model: read it
before granting anything. [From your phone](guide/remote.md) reaches every
box from a phone through tmux. [What changed](changelog.md) is the history.

The working documents, [Concept](concept.md) and [Status](status.md), are
rendered here unchanged from the repository root.
