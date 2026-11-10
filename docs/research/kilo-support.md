# Adding Kilo CLI: a fourth product, and a rewrite kilo judges

The question: what does Kilo CLI need from wormhole and from `alphaca`, and
does rtk keep working in it?

Answer up front: **one registry entry, two fixes it exposed in wormhole,
and one plugin the role must own.** Kilo reads its instructions, model,
login and permissions the way the registry already describes. What it
exposed: a start re-sorted every key of an agent's config, which in kilo
reorders permission rules, and the product names were spelled by hand in
the help and the usage line. What the role owns: rtk ships no kilo hook,
and its OpenCode one breaks kilo's read-only agents.

Every claim below was checked against Kilo CLI 7.8.15, the
`kilo-linux-x64-musl` build behind tag `v7.8.15` of `Kilo-Org/kilocode`,
run locally in scratch homes, and against the source at that tag. A stub
OpenAI-compatible server stood in for the model: it asks for one bash
command, records every request, and so shows both what reached the model
and what ran.

## 1. What kilo is

Kilo CLI is a fork of OpenCode, binary `kilo`. The release publishes
`kilo-linux-{x64,x64-baseline,arm64}-musl.tar.gz` and
`kilo-cli-SHA256SUMS` beside them. Like codex it is a tree, not a binary:
`kilo`, its `tree-sitter/` grammars, which it finds beside its own path,
and a `bwrap` with seccomp helpers for its own sandbox. 285 MB unpacked.
The npm launcher picks the `-baseline` build on an x64 without AVX2.

The musl `kilo` is dynamic and needs `libstdc++.so.6` (`readelf -d`), which
an Alpine minirootfs does not have.

| Fact | Where |
|---|---|
| Global instructions: the first of `$KILO_CONFIG_DIR/AGENTS.md`, `~/.config/kilo/AGENTS.md`, `~/.claude/CLAUDE.md` | `session/instruction.ts` |
| Config: `~/.config/kilo/` `config.json`, `kilo.json`, `kilo.jsonc`, `opencode.json`, `opencode.jsonc`, merged in that order, later wins | `config/config.ts` |
| Kilo's own writes go to the first of `kilo.jsonc`, `kilo.json`, ... that exists; none: it creates `kilo.jsonc` | `globalConfigFile()` |
| A `.json` target is written with `JSON.stringify`, so it stays strict JSON | `kilocode/config/config.ts`; `kilo mcp add` into an existing `kilo.json` read back |
| Login: a database, mirrored to `~/.local/share/kilo/auth.json`, which a start imports | `core/src/credential.ts`; a copied `auth.json` listed by `kilo auth list` |
| `auth.json` is rewritten in place | its inode unchanged across `kilo auth logout` |
| Model: `-m`, or `model` in config; no variable | `--help`, `core/src/flag/flag.ts` |
| No folder trust: the workspace's `AGENTS.md` loads unasked, beside the global one | both reached the stub model |
| Kilo's sandbox is off unless a config enables it | `kilocode/sandbox/config.ts`, sandboxing docs |
| Device-code login for the Kilo Gateway | `kilo-gateway/src/auth/device-auth.ts` |
| `KILO_API_KEY` empty is the same as unset | `provider.ts`: `env[item]` truthiness, `find(Boolean)` |

## 2. The registry entry

| Field | Value | Why |
|---|---|---|
| `command` | `kilo --auto` | Auto-approves every ask no rule denies, in the TUI wormhole starts |
| `instructions` | `.config/kilo/AGENTS.md` | Read wherever kilo starts |
| `pointer` | `Symlink` | No import syntax; the symlink was followed into the model's system prompt |
| `model_env` | none | Kilo reads no variable for it |
| `config` | `.config/kilo/kilo.json`, `model` key, nothing settled | See below |
| `credential_files` | `.local/share/kilo/auth.json` | |
| `credential_write` | `InPlace` | Same inode after a rewrite, so a shared file survives one |
| `env` | `KILO_PERMISSION={"*":{"*":"allow"}}` | See below |

**Why both a flag and a variable.** `--auto` is a TUI mode: the TUI answers
each ask with "once". It reaches that process only. `kilo run`, a `kilo`
typed in an attached shell and any other client of its server ask as
usual, and a headless ask is a denial. `KILO_PERMISSION` is kilo's runtime
overlay, applied after every config file, project ones included
(`config/config.ts`, last in the load). The rule is the one kilo's own
`/auto-approve` saves. Checked: with `bash: ask` arriving in
`KILO_CONFIG_CONTENT`, a headless `kilo run` failed on the ask; with the
overlay it ran.

The flag still matters with the variable set. Kilo forces an ask for an
edit to a project's `AGENTS.md`, `kilo.json` or `.kilo/`, and for a read of
`.env`, whatever a rule allows (`kilocode/permission/config-paths.ts`,
`test/kilocode/permission/env-read.test.ts`). The TUI's auto mode answers
those; nothing else does.

**Why `kilo.json` and not `kilo.jsonc`.** A start merges this file, so it
must parse as JSON. Made by wormhole before kilo first runs, it is the
file kilo writes to from then on, and kilo keeps a `.json` one strict. With
no wormhole seed, a run of the role's hook left a `kilo.jsonc`; with the
seed, one `kilo.json` held kilo's own `$schema` and `mcp` entries. A
`kilo.jsonc` a person adds later is read after it and wins.

**Why nothing is settled in it.** Permission is the only question the box
answers for kilo, and the variable answers it on more paths than a file
could: a project's config is read after the global one.

## 3. What changed in wormhole beyond the entry

**A start keeps an agent's keys in the agent's order.** `seed::config_file`
parses the whole file and writes it back. Without `preserve_order`,
`serde_json` and `toml` hold a table as a `BTreeMap`, so every start
re-sorted every key the agent had written. Harmless for claude, codex and
grok. Kilo takes the last matching permission rule, so
`{"npm *": "ask", "*": "allow"}` sorted to `{"*": "allow", "npm *": "ask"}`
and npm started asking. Pinned by
`a_merge_keeps_the_agents_keys_in_the_agents_order` for JSON and TOML;
it failed with the sorted output before the feature was turned on.

**Product names come from the registry.** `--run needs ...` and the
`wormhole box` usage line are rendered from `manifest::products()`. The
help page is prose in constants, so a test now fails when a product is
missing from its `--run` line, its `run = [...]` example or its hook
example.

## 4. The role

- **Install.** `install_tree` now serves codex and kilo: the vendor's
  tree under `~/.local/<cli>`, `~/.local/bin/<cli>` a link into it. Kilo's
  tarball is proved against `kilo-cli-SHA256SUMS` before extraction; on an
  x64 without AVX2 the baseline build is taken. The new tree's binary
  must answer `--version` before the old tree goes, which also fixes a
  codex case: the check used to run after the swap, so a broken download
  had already replaced a working codex when the hook said "keeping" it.
  `installed_version` reads the first number in a version line, because
  `kilo --version` prints a bare `7.8.15` and the old parse returned
  nothing, which would have meant a 69 MB download on every start.
- **`libstdc++`** in the image, named, with a test for every Alpine recipe
  that runs kilo. Before, it arrived only because `build-base` pulls it.
- **Skills** through `npx skills add ... -a kilo -g`. The installer puts
  them in `~/.agents/skills`, one of the five directories kilo reads
  (`~/.kilo/skills`, `~/.config/kilo/skills`, `~/.agents/skills`,
  `~/.claude/skills`, `~/.kilocode/skills`); `kilo debug skill` listed each
  once.
- **Caveman** is skills only for kilo, as its own install table says
  ("auto-activates: No"), and as it is for codex and grok. `ROLE.md`
  carries the ultra rule; `CAVEMAN_DEFAULT_MODE` the default. Caveman's
  `caveman kilo` launcher routes the model through its proxy and is not
  used.
- **context7** through `kilo mcp add context7 -- npx -y
  @upstash/context7-mcp`. Given a name, `mcp add` writes the global config
  and never the workspace's (`cli/cmd/mcp.ts`).
- **Every download** goes through `web`, curl with a speed floor. A
  connect timeout does not end a transfer that stalls: a test download
  stopped at 24.8 MB and held the hook until it was killed. Now curl gives
  up below 1 KiB/s for 30 s, checked against a server that sends 5 KB and
  goes quiet.

The whole hook ran in scratch homes for kilo and codex, twice each: the
second start downloaded nothing and skipped the setup. A wrong checksum
kept the installed kilo and removed the half-built tree; with none
installed it stopped the start with "nothing to run".

## 5. rtk: the trap

rtk 1.0.1 has no global kilo integration. `rtk init --agent kilocode` is
for the old VS Code extension: it writes `.kilocode/rules/rtk-rules.md`
into the workspace and asks the model to prefix `rtk` itself. Its OpenCode
plugin loads in kilo and rewrites `git status` into `rtk git status`, and
kilo then judges the rewritten text: the log shows
`evaluated permission=bash pattern="rtk git status"`.

That breaks every agent kilo restricts by command. `plan` and `ask` deny
bash and allow a list (`git status *`, `git log *`, ...); `explore`, the
subagent `code` hands searches to, does the same. Through rtk's plugin a
`plan` box got "The user has specified a rule which prevents you from
using this specific tool call" for `git status`, and an `explore`
subagent the same for `git log`. Without the plugin both ran. rtk's own
guard reads OpenCode's config files, which know nothing of kilo's agents.

The role's plugin, `~/.config/kilo/plugins/rtk.js`, rewrites only where
the spelling cannot change the verdict. Kilo merges a session's rules
with its agent's and takes the last match, with its own wildcard for the
rule's permission. If, in the agent's rules and in the session's, the last rule
that can speak for bash has pattern `*`, every command gets that rule's
verdict and the rewrite is safe. The agent comes from `chat.params`, which
kilo calls for each model request with the session and agent; the rules
from the plugin's client (`app.agents()`, `session.get()`), about 20 ms.
Anything it cannot read is not rewritten. It then asks
`rtk hook opencode` for the rewrite, the protocol rtk keeps for this.

Checked with the real kilo: `code` rewritten and condensed, `plan` and an
`explore` subagent ran as written. `crates/wormhole/tests/alphaca_hook.rs`
runs the plugin text straight out of the hook under node, with a stand-in
client and rtk, across the cases. Making it rewrite everywhere failed
three of them; matching a rule's permission by equality failed the
wildcard one.

rtk's engine already has a `kilocode` profile wired to `.kilo/plugin/rtk.ts`
that `rtk init` does not use yet. When rtk ships a kilo hook that knows
kilo's rules, this plugin should go.

## 6. Concept map

| | Kilo CLI |
|---|---|
| Home | `~/.config/kilo/`, `~/.local/share/kilo/` |
| Global instructions | `~/.config/kilo/AGENTS.md` |
| Config | `~/.config/kilo/kilo.json[c]`, JSON with comments allowed |
| Login | `kilo.db`, mirrored to `~/.local/share/kilo/auth.json` |
| Key / model | `KILO_API_KEY` / `model` key or `-m` |
| Permissions off | `--auto` plus `KILO_PERMISSION` |
| Headless | `kilo run` |
| Update | release tarball; it self-updates only an npm install |

## 7. What no setting removes, and what the box settles

- Edits to a project's `AGENTS.md`, `kilo.json` or `.kilo/`, and `.env`
  reads, ask everywhere except the TUI wormhole starts.
- A skill's shell block and an escape from kilo's own sandbox wait for a
  human even under `--auto`: the server refuses a reply that is not marked
  interactive.
- A repository's `.kilo/kilo.json` may turn kilo's sandbox on, and global
  config cannot turn it off. Inside a box its `bwrap` is not expected to
  start; kilo then refuses the tool with its reason rather than running it
  unconfined.
- The overlay merges into the root rules: its `*` replaces a `*` already
  there, in place, or lands after the rest. Root rules before it lose, a
  `deny` included, as they would to kilo's own `/auto-approve`; rules after
  it in the same object, and an agent's own rules, still hold. A role that
  wants root rules back declares `[env.KILO_PERMISSION]`.
- On first start kilo installs `@kilocode/plugin` into
  `~/.config/kilo/node_modules` through npm; without the registry, plugins,
  this one included, do not load.

## 8. Pre-attack

- **The plugin mirrors kilo's wildcard.** If kilo changes how a rule's
  permission matches, the copy drifts. It errs toward rewriting less only
  when kilo's matching narrows; a widening would be missed.
- **`chat.params` is the agent's only source.** A tool call in a session
  whose model call the plugin did not see is left as written, so a
  plugin loaded mid-session rewrites nothing there until the next call.
- **The plugin's session map is never pruned.** One short string per
  session for the life of the server.
- **Not run in a real box.** Everything above ran on the host in scratch
  homes; userns-dependent paths, kilo's sandbox among them, were not.
  Two stub runs in a row sat after printing their answer until the
  120-second timeout, while this machine's DNS was flapping; every run
  after them, same setup, exited on its own.
