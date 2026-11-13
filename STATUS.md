# wormhole: status

What works, what is next, what is missing on purpose, and how to test.
Update it in the same commit as the change. Why things are this way:
`CONCEPT.md`. History: `CHANGELOG.md`.

## What works

Everything in `wormhole help`: `doctor`, `init`, `build`, `box`, `ps`,
`attach`, `stop`, `rename`, `reset`, `remove`, `role`, `gc`, `secret`,
`version`, and the panel (bare `wormhole`). The guide explains each one:
<https://naborka.github.io/wormhole>.

Four products run in a box: `claude`, `codex`, `grok`, `kilo`. One role
ships here: `roles/alphaca`.

## Next

| What | Why |
|---|---|
| Edit grants in the panel and save them to the manifest | today you edit the file |
| A cap on what a role may ask for | today the approval screen is the only defence |
| Test `[limits]` under a real systemd | tests check the request, not the limit |
| Several agents in one box | needs its own namespaces per session; today each agent is its own box |

## Missing on purpose

The security gaps are in `CONCEPT.md`, under "What wormhole does not
protect". The rest:

| Gap | Why it stays |
|---|---|
| The agent is PID 1: it ignores signals it has no handler for, and reaps no orphans | fix it if zombies bite |
| `attach` refreshes variables for new sessions only; the agent keeps its start values | Linux cannot write another process's environment |
| A box started outside tmux, herdr or zellij cannot be reached from another terminal | ADR 0006 |
| A pinned role is installed with `role add`, not from the panel | fetching and approving should not be one keystroke |
| An image built but never started from shows as `unreferenced` | that is why `--unreferenced` is its own flag |
| The root copy is free on Btrfs and XFS, a full copy on ext4 | use `rootfs = "readonly"` there |
| A reused pid can make a dead box look alive until its folder is removed | fix it if it bites |

## Tests

```sh
cargo test --workspace                           # or: cargo nextest run --workspace
cargo test -p wormhole --features kernel-tests   # starts real boxes
```

The kernel tests need unprivileged user namespaces. A default container
has none, and neither has a wormhole box. There,
`tools/kernel-tests-in-vm.sh` runs them in a qemu VM: no root, no KVM,
about a minute once its 140 MB cache is filled.

CI (`.github/workflows/test.yml`) runs `cargo fmt --check`, `cargo
clippy` with the kernel tests compiled, and `cargo test --workspace` on
every push to `dev` and every pull request.

Before a commit: the tests above, and `typos`.
