# wormhole: status

State only: what works, what is next, what is knowingly missing, how to run
the tests. Update it in the same commit as the change it records. Why is in
`CONCEPT.md`. History is in `CHANGELOG.md`.

## What works

`wormhole help` is the full list of commands and flags. Each links to the
guide page that explains it.

| Command | Guide |
|---|---|
| `wormhole doctor` | [Install](https://naborka.github.io/wormhole/guide/install.html) |
| `wormhole init` | [Quickstart](https://naborka.github.io/wormhole/guide/quickstart.html) |
| `wormhole build` | [The manifest](https://naborka.github.io/wormhole/guide/manifest.html#what-a-second-run-does) |
| `wormhole box` | [Boxes](https://naborka.github.io/wormhole/guide/boxes.html) |
| `wormhole ps` | [Boxes: ids](https://naborka.github.io/wormhole/guide/boxes.html#ids) |
| `wormhole attach` | [Boxes: environment](https://naborka.github.io/wormhole/guide/boxes.html#the-environment) |
| `wormhole stop` | [Boxes: stopping one](https://naborka.github.io/wormhole/guide/boxes.html#stopping-one) |
| `wormhole rename` | [Boxes: renaming one](https://naborka.github.io/wormhole/guide/boxes.html#renaming-one) |
| `wormhole reset` | [Boxes: resetting one](https://naborka.github.io/wormhole/guide/boxes.html#resetting-one) |
| `wormhole remove` | [Boxes: removing one](https://naborka.github.io/wormhole/guide/boxes.html#removing-one) |
| `wormhole role add`, `list`, `show`, `remove` | [Roles](https://naborka.github.io/wormhole/guide/roles.html#managing-what-is-installed) |
| `wormhole gc` | [Boxes: reclaiming](https://naborka.github.io/wormhole/guide/boxes.html#reclaiming) |
| `wormhole secret` | [The manifest](https://naborka.github.io/wormhole/guide/manifest.html) |
| `wormhole` (the panel) | [Boxes: from the panel](https://naborka.github.io/wormhole/guide/boxes.html#from-the-panel) |

Four products run in a box: `claude`, `codex`, `grok`, `kilo`. One role
ships in this repository: `roles/alphaca`.

## Next

| What | Why |
|---|---|
| Edit grants in the panel and write them back to a manifest | `n` picks a role and previews it; changing a grant still means editing the file |
| A limit on what a role may ask for | today the approval screen is the whole defence |
| Reclaim `checkouts/` | `gc` proves images, bases and artifacts; a fetched role's checkout is never removed |
| Run a box under `[limits]` in a test | no test proves a limit holds |
| Several agents in one box | needs a separate namespace set per session; today each agent is its own box |

## Known gaps, deliberate

The security gaps are in `CONCEPT.md`, section 7. These are the rest.

| Gap | Closes |
|---|---|
| The agent is PID 1. It ignores a signal it has no handler for, and reaps no orphans | if zombies bite |
| A session started by `attach` gets refreshed variables; the agent's own process tree keeps its start values | never: Linux writes no other process's environment |
| A box started outside tmux, herdr or zellij can be reached from no other terminal | by design, ADR 0006 |
| A role pinned to a commit is installed by a typed `role add`, not from the panel | by design: fetching and approving is not a keystroke |
| An image built and never started from reads `unreferenced` | by design: that is why `--unreferenced` is its own flag |
| The root copy is `cp --reflink=auto`: free on Btrfs and XFS, a full copy on ext4 | use `rootfs = "readonly"` there |
| A reused pid can make a dead box look alive until its directory is removed | if it bites |
| `__run`, the internal command the kernel tests drive, inherits the host's environment and uses the host's `/usr` when given no image | when nothing needs it |

## Tests

```sh
cargo test --workspace                           # or: cargo nextest run --workspace
cargo test -p wormhole --features kernel-tests   # real boxes
```

The kernel tests start real boxes, so they need unprivileged user
namespaces. A default container has none: there they do not run. They also
run in a qemu VM whose kernel has user namespaces; no KVM is needed.

CI (`.github/workflows/test.yml`) runs `cargo fmt --check`, `cargo clippy`
with the kernel tests compiled, and `cargo test --workspace`.

Before a commit: the tests above, and `typos`.
