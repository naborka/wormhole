# What changed

Newest first, in plain words. Details are in the git history.

## Unreleased

### Safety

- **The approval screen shows the files a recipe runs.** A role's
  `preflight`, `instructions` and `rules` were shown only by path, yet
  the hook executes inside the box before the agent with the box's
  access. The screen now shows their contents, and the approval covers
  their exact bytes for local recipes: changing a hook or rule asks
  again, so a box cannot quietly change what another workspace runs.
- **SSH grants from the panel and host defaults are part of the
  preview.** The approval screen showed only `[access.ssh]` from the
  manifest, so a box could receive hosts from `ssh.toml` defaults or a
  per-box grant unseen. The preview now reads the effective host list,
  and the panel's new-box form rebuilds its preview from the arguments
  it will actually run (`--role`, `--run`, `--credentials`, `--env`,
  `-- CMD`).
- **A grant mounts what was checked.** A path was checked, then mounted
  by name, so another box could swap a folder for a link in between and
  get, say, your home mounted writable. Now the path is opened once, a
  link in it is refused, and the mount uses what was opened. Read-only
  grants are read-only all the way down: a writable mount inside one
  stopped the box before. Needs Linux 5.12.
- **A box can use an SSH key without holding it.** `[access.ssh]`
  names a key and the hosts it is for. Each box gets its own ssh-agent
  on your machine, and the agent signs only for those hosts. The key
  never enters the box, and the box cannot use it to log in to your
  machine. Hosts are configured from the panel or `wormhole ssh`; the
  alphaca role no longer pins a personal key or host list.
- **A role line cannot run a command on your machine.** A manifest
  could name `--upload-pack=<command>@<sha>` as its role, and `git
  fetch` ran it before any approval. Now only a repository address
  passes.
- **A box cannot widen itself.** The agent could edit `wormhole.toml`
  and the next start obeyed. Now a recipe runs only once you approve its
  exact text in its own file. Any change asks again, and so does the
  same text copied to another folder. A `wormhole.toml` that links out
  of its folder is refused. Approvals made before this are asked once
  more.
- **A kept secret is hidden wherever it is shown.** Only a variable
  marked `ask` was hidden. One filled with `wormhole secret set` but
  declared without `ask`, such as an API token with an empty default,
  showed in full in `wormhole ps`. Now every value from the secret store
  is hidden.
- **Grants are read-only.** `writable` asks for write. The alphaca
  role's `~/.ssh` was writable, so an agent could add a key and log in
  to your machine over ssh.
- **The workspace's `.git` is read-only.** A hook or config the agent
  wrote there ran in your own git, outside the box. A box that commits
  says `writable = [".git"]`.
- **The box cannot reach your machine's abstract sockets** (X11,
  D-Bus) on Linux 6.12 or newer, and has its own IPC namespace, so no
  shared memory with your desktop either.
- **Files your shell left open no longer reach the box.**
- **The build box is narrowed too:** the same filter, `no_new_privs`,
  and no admin capability.
- **A reused pid is never taken for a box.** `stop` could kill an
  unrelated process that took a dead box's pid, and a dead box could
  look alive. A box now runs while it holds its lock, and `stop` and
  `attach` hold its PID 1 by a pidfd and check its start time.
- **The box has an init.** The agent was PID 1, so it reaped no
  orphans (185 of 191 processes in one box were dead ones) and `stop`
  could only kill it. A small init now runs the agent, reaps, and
  passes `stop`'s request on; `stop` kills after five seconds.
- **The box has a network of its own.** It reached every service on
  your machine: sshd and CUPS on `127.0.0.1`, dev servers, databases,
  and whatever listened on your other addresses. pasta now gives it the
  internet and nothing of your machine, and cloud metadata is refused
  too. `network = "host"` opts out. Needs pasta (package `passt`).
- **The `alphaca` role opts out of that.** It sets `network = "host"`,
  so its boxes still reach every service on your machine. Remove the
  line to give them a network of their own; that needs pasta.
- **A planted link cannot trick a start** into writing or copying your
  files. Paths the agent owns are opened inside their folder.
- **`role remove` takes only a name.** `role remove ..` deleted all of
  wormhole's settings, secrets included.
- **`gc` leaves running boxes and builds alone.**
- **The box cannot type into your shell**, and x32 system calls no
  longer slip past the filter.
- **No start without proof** that the box's privileges are gone.
- **Kept secrets are private from the first byte.**
- **`attach` never borrows your environment** when the box's own cannot
  be read.
- **`[limits]` works.** It never did. It now needs a systemd user
  session.
- **The panel asks before it removes**, and Ctrl-D no longer stops a
  box.

### Fixes

- **An image builds behind a TLS gateway such as Cloudflare.** pacman
  did not trust your machine's CA bundle, so every download failed with
  "self-signed certificate". With `host_ca = true` it now does, only
  while it downloads, and the image keeps none of it. pacman also no
  longer gives up on a file the gateway holds back to scan.
- **Every box has `/dev/fd`, `/dev/stdin`, `/dev/stdout` and
  `/dev/stderr`.** Without them bash's `<(...)` failed.
- **A box granted SSH through the panel has `SSH_AUTH_SOCK` in every
  new session.** The variable went only into the first process, not the
  baked environment `attach` reads; it is now recorded at start and
  when a running box is granted hosts live.
- **`wormhole help <command>` and `<command> --help` work.** They print
  that command's own usage and exit 0 instead of rejecting `--help` as
  a bad flag or printing the whole page. The page's tab list comes from
  the panel's tab table, and the docs list all six tabs and products.
- **The panel does not freeze while the store, ssh or host tab
  gathers.** Those tabs read the disk, spawn `ssh` or probe the host in
  the background; the panel shows `loading…`, stays responsive and
  keeps its previous rows until the new sheet arrives.
- **A role cannot ship a box without `ssh`.** An image that installs
  packages now always gets `base` and `openssh`, so an SSH grant works
  whatever the role's `packages` says. Every image rebuilds once.
- **`gc` sizes what is really on disk.** It added up file lengths, so a
  running box's copy of its image read as 4 GB when Btrfs and XFS share
  those blocks, and a sparse or hard-linked file counted in full. Now
  each row is what removing that thing alone gives back, and the total
  counts shared data once. Units say GiB, since they always were.
- **No claim file is left behind.** A finished build, `remove` and `gc`
  now take away the lock file they hold. Build claims piled up and `gc`
  called them live forever. `gc` also took a gone box's lock and record
  without holding its claim, so a start in that moment could run twice.
- **A role's checkout claim is not mistaken for a box's.** `gc` judged
  it a lock left by a gone box and could take it mid-fetch.
- **`gc` takes a dead box whole.** Its record and claim went only on
  the next run.
- **Alphaca keeps one Claude in each box.** Claude's updater kept two
  older versions, about 400 MB each, in every box home.

- **The approval screen says which variables will be asked.** A
  variable with `ask = true` read as "empty default", so the screen
  hid that the start would ask for it and keep the answer for every box.
- **`wormhole help` says what network a box gets.** It said a box is on
  your machine's network. A box has its own unless the manifest says
  `network = "host"`.
- **Alphaca names `rtk bypass`.** rtk renamed `rtk proxy`, which is now
  only a deprecated alias.
- **A key pressed at a secret's question is not kept.** The answer is
  typed unseen, so Esc pressed there became the value, reached every
  box, and broke Gemini's settings file. Now such an answer is asked
  again, and `secret set` refuses one piped in. One kept before reaches
  no box: the next start says so and asks again.
- **`build` and `init` from the panel's command list ask where you can
  see.** They ran with their output caught, so a recipe's approval
  question was drawn where nobody saw it, and the next key answered it.
  Now they run on the terminal and wait for a key when done. A question
  is asked only when both what you type and what is shown are a
  terminal.
- A download the network broke is tried again, up to three times; a
  file that is not there fails at once.
- The `alphaca` hook replaces a CLI that no longer runs, such as a musl
  `claude` an Alpine image left in the home, so an old box moves to Arch
  with its home intact.
- A tree whose folders or files lock out their own owner is still
  copied and removed. Arch ships such files, and an agent can make them
  in its home, where they stopped `reset` and `remove`.
- `--env` works the same on `box` and `attach`.
- `build` takes only `--role`.
- Declaring `HOME`, `HOSTNAME` or `PATH` is refused; they were ignored.
- A mistyped command shows its usage. Refusals exit 1, mistakes exit 2.
- A failed start leaves one box to resume, not a new home per retry.
- `gc --unreferenced` also removes fetched role commits no role uses.
- `doctor` runs seven checks, each for something a box needs.
- Base archives from `docker export`, images with a linked
  `/etc/resolv.conf`, a path inside a granted folder, `package_sources`
  alone, and `share` then `copy` all work now.
- Many small panel fixes: quoting, wrapping, layout, error messages.
- Tests run on every push to `dev`. `tools/kernel-tests-in-vm.sh` runs
  the kernel tests where user namespaces are denied.

### Features

- **`go-triad` has a method.** One path for any work, a program or a quiz:
  find the problem, list requirements, compare approaches, fit the choices
  together, try the result. The agent shows a short brief before it changes
  a file. Rules only code needs are in their own file. Before, its
  instructions only named the model.
- **`go-triad` can open pull requests.** It installs `gh` and asks for
  `GITHUB_TOKEN`, as `alphaca` does; use a fine-grained token.
- **Boxes run Arch Linux, as it stood on one day.** A recipe names a day
  of the Arch Linux Archive, and every package is that day's version on
  every machine and every rebuild. Updating is moving the date. Tools
  are close to their latest releases, and glibc runs what musl could
  not. `package_caches` names live mirrors that serve the packages
  themselves, since the archive alone stalls on a whole image.
- **Network and login.** The box has its own network. `credentials =
  "none"`, `"copy"` or `"share"` picks its login; `--credentials` picks
  for one start. `dns` sets the resolver.
- **Five agents:** `claude`, `codex`, `grok`, `kilo`, `gemini`. A role
  can offer several, and each is its own box. Every box answers its
  agent's permission prompts up front, and Claude, Codex and Gemini ring
  the bell when they need you. Gemini takes "ask nothing" only from the
  command line, so a `gemini` you type in `attach` asks unless you add
  `--yolo`.
- **`[agent] rules`:** files the agent reads only when their subject
  comes up.
- **One box for every project:** `resume = "anywhere"`, or `box --id`
  in a new folder.
- **`ps <id>`** shows one box in full. **`attach`** opens a shell beside
  the agent.
- **Closing the terminal stops the agent.**
- **`rootfs = "readonly"`** starts without copying the image.
- **The panel:** five tabs (boxes, roles, store, secrets, host), `?` for
  keys, `:` for commands, `/` to filter, `n` for a new box, `N` to
  rename.
- **From a phone:** a box in a tmux window works with tmux and Moshi as
  they come.
- **The `alphaca` role** serves all five agents, keeps them current, and
  carries the tools a day's work needs, GNU ones included. The MCP
  servers it adds reach every project, not only the first one it ran in.
- **Alphaca hands easy work to cheaper models.** In Claude, Haiku
  searches and reads code and makes easy, well-specified changes, Sonnet
  takes the middle, and Opus or Fable keeps design and the hard calls.
  Claude's own search agent ran on the main model before; now it runs
  on Haiku. Opus checks each handed-off change by running its tests.

### Removed

- Alpine recipes. A `package_sources` line without `$repo` is refused
  by name.
- The broker. See below.
- Commands: `allow`, `deny`, `usage`, `env` (now `ps <id>`), `tui` (now
  bare `wormhole`), `run` (now `box -- CMD`).
- Keys: `[access] egress`, `network`, `broker`; `[runtime] snapshot`;
  `required` and `secret` under `[env]`.

## Before 2026-09-08

The first design gave the box no network. A helper on your machine, the
broker, held your login and passed the agent's requests on. A list in
the manifest named the only other hosts the box could reach.

It worked in tests and broke real agents. They open several connections
at once, hold one open, and call services the broker could not log in
to. A few times a day the agent hung. On 2026-09-08 the broker went, and
the box got your network and a login you choose.
