# Attach runs under the baked env, and its `--env` changes stick

An attach used to carry the attaching shell's whole environment into the
box, so variables the start had declared went missing in later sessions.
Now a start writes the environment it worked out (`boxes/<pid>/env.toml`),
and every attach runs under exactly that, refreshed: a value the attaching
shell exports wins, the baked one stays otherwise, and `fixed` never
moves. `--env` on an attach writes the change back, so a box has one
environment, not one per session.

The agent's own processes keep their start values. Linux cannot write
another process's environment, so a refreshed value reaches the agent
only in a session started anew.

Considered and rejected: working the environment out again from the
manifest at attach time, which loses values the host no longer exports
and may not match the running box; `--env` that lasts one session, since
a change that silently vanishes on the next attach surprises more than
one that sticks, and `wormhole ps <id>` shows what stuck.
