# From your phone

A box runs in the terminal you start it in. Start it in a tmux window,
and a phone running Moshi, or any SSH app, can list it, open it on the
live agent and leave it running. wormhole runs no server for this and
asks tmux for nothing. tmux and Moshi work as installed.

```
phone --(mosh over Tailscale)--> host: tmux session > window > wormhole box > agent
```

## On the host, once

```sh
sudo pacman -S tmux mosh openssh      # or apt, dnf, apk
```

Use OpenSSH with keys only (`PasswordAuthentication no`), reached over
Tailscale or WireGuard. mosh starts `mosh-server` through it. Any phone
app needs this to reach a host, box or no box.

## On the phone

1. Install Tailscale and Moshi, and join the tailnet.
2. Add the host: its tailnet address, your user, and a key Moshi made.
   Use mosh. Easy Pair, the QR code, only installs that key; it is not
   moshi-hook.
3. Connect. The session picker lists every tmux session; tap one. The
   picker needs Moshi Pro after ten free uses. Without it, skip to the
   shell and run `tmux new -A -s main`.

## Every day

- **One box per tab.** Open a tab (`c` in Moshi's tmux panel, `prefix c`
  on a desktop) and start a box in it: `wormhole box`, or `wormhole` for
  the panel and Enter on a box. The panel runs the box right there and
  comes back when it ends.
- **Find it again** with Moshi's number row, or `prefix` and the number.
  Every box tab is called `wormhole` until you rename it with
  `prefix ,`.
- **Leave it running.** Detach (`prefix d`), close the app or lose the
  network: every box keeps running in its tab. Stop one with `wormhole
  stop` or `d` in the panel.
- **A shell beside the agent:** `wormhole attach api` from any terminal,
  or `wormhole attach api -- <cmd>` for one command. The agent stays in
  its tab.

A box started outside tmux, herdr or zellij lives and dies with its
terminal, like any program, and no phone can reach it.

## When a box needs you

Claude Code and Codex boxes ring the terminal bell when they need you,
unless the box was set up otherwise. tmux marks that tab with `!` and
passes the bell on to every attached terminal. A push to a locked phone
needs your Moshi token on the host and something there to send it;
wormhole sends none.

## Keep tmux's defaults where boxes run

They are the safe ones:

- `set-clipboard` stays `external`. Moshi's clipboard page asks for
  `on`, which lets any pane, every box included, read what you last
  copied in tmux. tmux 3.7 and later can block that with `get-clipboard
  off`.
- `allow-passthrough` stays `off`. No box needs it, and with it on a box
  can write anything to your phone's terminal.
- `allow-rename` stays `off`, so a box cannot rename your tabs.

## Never

- **moshi-hook.** Its gateway on `127.0.0.1:24543` obeys whoever reaches
  it: it types into panes, reads and writes files, and opens
  workspaces. Every box is on your network and can reach it. Moshi's
  terminal, picker and tabs work without it; leave its "Hooks: needs
  attention" as it is.
- **Tailscale SSH.** `tailscale up --ssh` trusts every process on a
  tailnet device, and a box is a process on this one. With it on here,
  or on any device this one can reach, a box can open an SSH session
  there without a key.
- **Granting `/tmp`, `$XDG_RUNTIME_DIR`, `~/.config/herdr` or a tmux
  socket folder.** Each would hand a box the multiplexer's control
  socket, and with it every pane on the host.

## herdr and zellij

The same holds: a box in a herdr or zellij pane is that pane's program,
and Moshi lists their sessions too. herdr watches each agent from the
host and shows whether it is working, blocked or done. Do not run tmux
inside a herdr pane: herdr cannot see an agent behind it.

Why it works this way: ADR 0006,
`docs/adr/0006-a-box-keeps-its-terminal.md`.
