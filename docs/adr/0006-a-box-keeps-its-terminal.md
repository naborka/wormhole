# A box keeps the terminal it was started in

A box runs in the terminal it was started in, and wormhole asks no
multiplexer for anything. It starts, resumes, renames and focuses no
tmux session or pane, reads no `TMUX`, and has no setting about any of
it. In a tmux window, a Moshi tab, the box is that window's program, so
tmux and every phone client that speaks tmux can list it, show it,
detach and reattach, and hear its bell, with no setup. The panel runs
each session on its own terminal and draws itself again when the session
ends.

`wormhole attach` with no command opens a shell in the box. Reaching the
agent's own terminal is the multiplexer's job. The old default started a
second agent on the same home, which nobody asked for.

What the box still owes the terminal is all inside the box. It keeps the
caller's PTY with nothing in between, so the bell, titles, focus reports
and keys pass through as the agent wrote them. `TERM` crosses with its
description. `TMUX` and `TMUX_PANE` never cross, since an agent that saw
them would drive a tmux server it cannot reach. Every agent rings the
bell when it needs you: Claude Code's default does nothing in a terminal
it does not know, tmux included, and Codex's rings only after a focus-out,
which tmux sends only with `focus-events on`. So both are set to ring
where the agent has no setting of its own.

tmux's defaults are also the safe ones, and nothing here asks to change
them. The phone guide lists which settings to leave alone and what never
to run on a host with boxes.

Considered and rejected: the first, never released version of this
decision, which gave each panel session inside tmux, and each start
outside a multiplexer, a tmux session of its own. In a tab the user had
made for a box, it moved the client to a session nobody asked for, and
made wormhole a tmux client with rules of its own. Also rejected:
sending pushes, which needs the owner's Moshi token and a hook on the
host, when no computer should need one to run a box; naming the tab
after the box, which tmux already does after the running program; and a
PTY supervisor of wormhole's own, a second multiplexer no phone client
speaks.
