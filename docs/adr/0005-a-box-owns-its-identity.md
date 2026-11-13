# A box owns its identity, and a role's box may serve many workspaces

A box is made from one recipe (a workspace's own manifest, or a role by
its source) and one product, both fixed for its life. The workspace is
not part of its identity: it is a fact about a run, kept as the list of
workspaces the box has run in.

A bare start resumes a box that ran here. A role that says `[agent]
resume = "anywhere"` may resume one from any workspace, so one home keeps
its login and everything its hook installed for every project. `--id`
starts a role's box in any workspace; naming it is the consent. A box
made from a workspace's own manifest runs only there, and such a
manifest cannot say `anywhere`: a cloned repository must not decide how
far its own box reaches.

The record lives outside the home, in `records/<key>.toml` beside the
lock. The home belongs to the agent, and a record there let a session
rewrite its workspace, which the next start then mounted, or its role,
so another role's start picked up its home. A box is found by its id,
never by the folder a command is typed in.

One process per box stays. wormhole's own start-time writes would race a
live agent, and Codex writes `auth.json` without a lock. A busy shared
box makes a start take another box instead.

`gc` calls a box dead when nothing can start it: its workspaces are gone
and its recipe resumes only where it ran, or its role's folder is gone.
A box of an `anywhere` role outlives its projects.

Considered and rejected: sharing pieces of the home (`~/.cargo`, the
login) between per-workspace boxes, which is a second policy language
with the same reach; sharing for every role by default, which would let
an untrusted clone started with a role join a home holding every other
project's history; a claim per box and workspace.
