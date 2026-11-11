# What changed

Written for a person, not a machine. Newest first. The detail of every
entry is in the git history.

Wormhole runs a coding agent inside a box. The box only sees what you
explicitly hand it. Everything below is about making that sentence more
true.

## Unreleased

### Safety fixes

- **A planted link cannot lead a start onto your machine.** The agent owns
  the box's home, the image and the workspace's manifest folder. A link it
  left there could make the next start overwrite one of your files, or
  copy one of your secrets into the box. A start now opens every such path
  through a folder handle the kernel keeps inside that folder.
- **`wormhole role remove` takes a name, never a path.** `role remove
  /some/dir` deleted that folder, and `role remove ..` deleted wormhole's
  whole settings folder with the kept secrets. It now refuses anything
  that is not a role's name, and never deletes a role you wrote by hand.
- **A box cannot widen itself.** `wormhole.toml` sits in the workspace,
  where the box can write it, and the next start read it without a
  question: an agent could add a grant or ask for your login. A recipe on
  this machine now runs only once you have approved its text. The first
  start shows what it grants and asks; a changed manifest is asked about
  again; off a terminal an unapproved one is refused. The same holds for
  a role kept in a directory, and for the one line by which a workspace
  names its role.
- **`gc` removes nothing a running box or a running build is using.** It
  could delete the home of a running box whose folder had moved, and an
  image that was still being built. It now holds the box's or the build's
  lock while it removes.
- **The box cannot type into your shell.** It holds the terminal you
  started it from, and two terminal requests let it push text into that
  terminal as if you had typed it. Both are denied. A second doorway into
  denied kernel calls (the x32 call numbers) is closed too.
- **A box that cannot prove its privileges are gone does not start.** An
  unreadable answer counted as "none left". It is a refusal now, and the
  box also proves it can never gain privilege by running a program.
- **Your kept secrets are never readable by others, not for an instant.**
  The file was written first and closed to others a moment later.
- **`wormhole attach` never borrows your whole environment.** A box whose
  recorded environment could not be read got the attaching shell's
  variables instead. It refuses, and says to restart the box.
- **`[limits]` works.** It never did: wormhole made the box's cgroup
  inside its own, and the kernel refuses to limit the children of a
  cgroup that holds a process, which wormhole's always does. A limited
  box now runs in a scope made by your systemd (`systemd-run --user`),
  starts inside it, and a bad value is refused before anything runs. A
  host with no systemd user session refuses a manifest with `[limits]`.
- **The panel's command list asks before it removes.** Choosing "remove"
  from the `:` list deleted the box at once. It asks, as the `x` key does.
- **Ctrl plus a letter is not that letter.** In the panel Ctrl-D acted as
  `d`, which stops a box. A Ctrl chord is ignored, and Ctrl-C leaves the
  screen that is up, as escape does.

### Other fixes

- `--env` means the same at a start and on an attach, and when a flag is
  repeated the last one wins everywhere.
- `remove`, `reset` and `rename` say which kept home could not be read
  before refusing a name: that home may be the box you meant.
- A base image archive whose paths carry no leading `./`, as `docker
  export` writes them, builds. Its `/dev` was not skipped.
- A command typed wrong is answered with how it is typed, taken from the
  help page itself, so the two cannot disagree. Every refusal exits 1 and
  every mistyped command exits 2, as the help page says.
- Panel: a command in quotes stays one argument (`sh -c 'ls -la'`); a
  long line in the permission preview wraps instead of being cut, and its
  last line can be reached on a small terminal; a long path on the store
  tab no longer pushes the other columns out; roles that can start are no
  longer drawn in red; `n` where there is nothing to start from says so
  and stays; a secrets file that cannot be read or written is said on
  the panel instead of closing it.
- `wormhole gc` now lists the commits of fetched roles too. One no role
  is pinned to any more is `unreferenced`, and `--unreferenced` takes it
  with its approval.
- Declaring `HOME`, `HOSTNAME` or `PATH` is refused. Wormhole sets these
  for every box; a declared one was accepted, shown by `ps`, and ignored.
- A recipe that names only `package_sources` now writes them into the
  image, as its digest always claimed.
- `wormhole build` takes `--role` and nothing else. It took every `box`
  flag and ignored them.
- A start that fails leaves a box the next start resumes, not a home
  nothing can name. Each retry no longer makes another.
- A host path bound inside a granted folder is mounted after the folder,
  so the folder does not hide it. The CA bundle of `host_ca` was hidden
  this way.
- `credentials = "copy"` after `"share"` leaves a working login in the box.
- An image whose `/etc/resolv.conf` is a link starts.
- `wormhole doctor` runs five checks, each one about something a box
  needs: user namespaces, their limit, safe path opening (Linux 5.6),
  a limited systemd scope, and cheap copies where images are kept.
- A manifest that still names a removed key is refused like any unknown
  key.
- The test suite runs on every push, and the kernel tests start real
  boxes. Where user namespaces are denied, `tools/kernel-tests-in-vm.sh`
  runs them in a small VM.

### The network and the login

- A box is on your machine's network and talks to the model service for
  itself.
- You pick what it logs in as: `credentials = "none"` (log in inside the
  box), `"copy"` (your login, copied in once) or `"share"` (your login
  file, used by both). `wormhole box --credentials MODE` picks for one
  start.
- `share` is refused for an agent that cannot save a shared login, before
  the box starts. Grok is one.
- `dns` names the resolver for the running box as well as the build.
  Without it the box uses your machine's own.

### Agents

- Four agents run in a box: `claude`, `codex`, `grok`, `kilo`.
- A role can offer several: `run = ["claude", "codex"]`. A terminal asks
  which, or `--run` names one. Each is its own box, with its own login and
  history.
- Every box answers its agent's permission and trust questions before it
  starts, so the agent never stops to ask.
- A role can ship rule files the agent reads only when their subject comes
  up: `[agent] rules`.
- Claude and Codex boxes ring the terminal bell when they need you.
- Codex may delete files in a box. With prompts off it refused `rm`.
- A start leaves an agent's own settings in the order the agent wrote
  them. Kilo reads its permission rules in order.

### Boxes

- One box can serve every project: `resume = "anywhere"` in a role. Any
  role's box can be brought into a new folder with `wormhole box --id`.
- What wormhole knows about a box is kept outside the box's home, where
  the agent cannot rewrite it.
- `wormhole ps <id|name>` shows one box in full: every folder it worked
  in, and its environment while it runs.
- `wormhole attach` opens a shell beside the agent, not a second agent.
- A box ends when the `wormhole` that started it ends. Closing the
  terminal no longer leaves an agent running over your files.
- A box cannot make a new namespace to win its privileges back: a kernel
  filter denies it. An attached shell is held to the same limits.
- A start prints one line only when the box got more than the baseline.
- `rootfs = "readonly"` starts a box without copying the image.
- Tools the agent installs into `~/.local/bin` are found first, in every
  shell.

### The panel

- Five tabs: boxes, roles, store, secrets, host.
- `?` lists the keys of the screen you are on. `:` lists every command.
  `/` filters the list.
- `n` shows everything a start can be told, as the command line it is.
- Enter on an idle box asks which folder to start it in.
- `N` names a box. The panel comes back when a session ends, and fits the
  terminal it is drawn on.

### From a phone

- A box started in a tmux window is reachable from a phone with tmux and
  Moshi as installed. wormhole asks tmux for nothing.

### The `alphaca` role

- One role for all four agents. `alphaca-codex` and `alphaca-grok` are
  gone.
- It installs each agent into the box's home at start and keeps it
  current. Skills are named and pinned, and set up once per box.
- It carries the tools a day's work needs: GNU utilities, a Rust
  toolchain with `mold` and `nextest`, `pnpm`, `python3`, PostgreSQL,
  `ripgrep`, `fd`, `ast-grep`, `jq`, `shellcheck`, `typos`.
- Every Alpine recipe shipped here installs the GNU `grep`, `find`, `sed`
  and friends: agents write GNU flags, and BusyBox refuses them.

### Removed

- The broker, on 2026-09-08. See the next section.
- `wormhole allow`, `wormhole deny`, `wormhole usage`, `wormhole env`
  (now `wormhole ps <id>`), `wormhole tui` (bare `wormhole`), and
  `wormhole run` as a public command (`wormhole box -- sh`).
- `[access] egress`, `network` and `broker`; `[runtime] snapshot`;
  `required` and `secret` under `[env]`.

## Before 2026-09-08

The first design gave a box no network at all. A helper on your machine,
the broker, held your login and passed the agent's requests to the model
service. A list in the manifest named the only other hosts a box could
reach, and `wormhole allow` changed that list while the box ran.

It was built, it worked in tests, and it was removed on 2026-09-08. Real
agents kept breaking on it: they open several connections at once and
hold one open, and they call services the broker could not log in to. A
few times a day the agent hung or ran half-working. The tool exists to run
agents on their own, so the box got your machine's network and a login you
choose.

Built in that time and still here: the manifest, images proved by digest,
roles from a folder or a pinned git commit, boxes with ids and names, the
panel, `ps`, `attach`, `stop`, `rename`, `reset`, `remove`, `gc`, `init`,
`secret`, `[limits]`, `host_ca` and `wormhole help`.
