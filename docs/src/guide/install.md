# Install

wormhole is one binary. Install it from the repository:

```sh
cargo install --git https://github.com/naborka/wormhole --locked wormhole
```

It lands in `~/.cargo/bin`. Run the same command to update. `--locked`
uses the dependency versions the repository was tested with.

Then check your machine:

```sh
wormhole doctor
```

It runs seven checks and says what works and what does not. Exit code 0
means boxes will run.

Then read the tool itself. It is one page:

```sh
wormhole help
```

## Requirements

- Rust 1.97 or newer, to build it.
- Linux 5.12 or newer with unprivileged user namespaces. Most desktop
  distros have them on.
- `curl`, GNU `tar` and `zstd`: Arch's bootstrap is a `.tar.zst`.
  Btrfs or XFS make image copies free; other filesystems work, only
  slower.
- pasta (package `passt`), for a box's own network. Without it only
  `network = "host"` boxes start.
- A systemd user session, only if a manifest uses `[limits]`.

## Working on wormhole itself

```sh
git clone https://github.com/naborka/wormhole
cd wormhole
cargo install --path crates/wormhole
```

Or link the release build, so a rebuild is enough after each change.
Pick one way, not both:

```sh
cargo build --release
ln -s "$(pwd)/target/release/wormhole" ~/.local/bin/wormhole
```
