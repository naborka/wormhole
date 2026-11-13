# What is wormhole

wormhole runs a coding agent in a box. The box sees one folder of yours,
the workspace, and nothing else of your machine. The agent runs with its
permission prompts off, because the box, not the prompt, holds the line.

Inside the box the agent gets:

- the workspace, read-write, at its real path
- a fresh copy of the image, deleted on exit
- its own kept `$HOME`, so logins and history survive
- only the host paths and environment variables `wormhole.toml` names
- a network of its own: the internet, not your machine
- the login you pick

No daemon, no root, no Docker. One Rust binary on Linux namespaces.

```sh
wormhole doctor  # can this machine run boxes?
wormhole init    # write a wormhole.toml here
wormhole box     # run the agent in this workspace
wormhole         # the panel: every box
```

`wormhole help` lists every command and flag on one page.

## Where to go next

- [Install](guide/install.md) and the [Quickstart](guide/quickstart.md)
  get you running.
- [The manifest](guide/manifest.md) explains every key.
- [Boxes](guide/boxes.md): several per workspace, resuming, cleaning up.
- [Roles](guide/roles.md): one recipe for any workspace.
- [Credentials](guide/credentials.md): how the agent logs in.
- [What the box can reach](guide/access.md): read it before you grant
  anything.
- [From your phone](guide/remote.md): every box from a phone, through
  tmux.
- [What changed](changelog.md).

The working docs, [Concept](concept.md) and [Status](status.md), come
straight from the repository root.
