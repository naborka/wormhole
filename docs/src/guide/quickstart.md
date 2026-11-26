# Quickstart

## 1. Write a manifest

```sh
wormhole init
```

This writes `wormhole.toml` in your workspace, the whole recipe for the
box: Arch Linux, Node, Claude Code, a network of its own, and no login of
yours. On
the first start you log in with `/login` inside the box, and the box
keeps that login. [Credentials](credentials.md) shows the other two
ways.

```toml
{{#include ../../../templates/wormhole.toml}}
```

`init` never overwrites a manifest. Every key is in
[the manifest](manifest.md). Read [what the box can reach](access.md)
before you add a grant.

## 2. Build the image (optional)

```sh
wormhole build
```

It fetches the base, checks its digest, installs the packages and runs
the build lines. Run it again and it prints `image ready` without doing
anything. Skip it and the first `wormhole box` builds instead.

## 3. Run the agent

```sh
wormhole box
```

The agent starts in a fresh copy of the image, in your workspace, in
your terminal. When it exits, the copy is deleted and its home stays.

The first start shows what the box gets and asks you to approve. It asks
again only when `wormhole.toml` changes, because the box can edit that
file. A manifest from `wormhole init` is already approved. With no
terminal to ask on, an unapproved manifest is refused.

Run `wormhole box` again later and you get the same box back, with its
history.

```sh
wormhole box -- sh               # your command instead of the agent
wormhole box --new --as api      # another box here, named api
wormhole box --run grok          # pick the CLI
wormhole box --credentials copy  # your login, for this start only
wormhole ps                      # what runs; --all for every box
wormhole attach api              # a shell in a running box
wormhole stop api                # end it; the home is kept
```

A box's id is the 12 characters `wormhole ps` prints. A name from `--as`
works everywhere an id does. [Boxes](boxes.md) has the rest: rename,
reset, remove.

## 4. Or use the panel

```sh
wormhole
```

Every box, most recently used first. Enter joins a running box or starts
an idle one. `n` makes a new box: pick this workspace's manifest or a
role, then a CLI, then check the preview. `d` stops, `x` removes, `r` resets. The last two ask first, and
only `y` says yes. `?` lists every key.

## 5. Get disk back

```sh
wormhole gc                          # report only
wormhole gc --delete                 # remove what is proven dead
wormhole gc --delete --unreferenced  # and images no box uses
```

`gc` deletes only what it can prove is unused.
[Reclaiming](boxes.md#reclaiming) explains how.
