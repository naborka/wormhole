# One role may run several products, and each product is its own box

A role is a persona and a toolchain, not a vendor CLI. Copying `alphaca`
into `alphaca-codex` and `alphaca-grok` made one persona into three
folders with three copies of `ROLE.md`. So a role names every product it
offers (`run = ["claude", "codex", "grok", "kilo"]`), and `--run` picks
one. Each product gets its own box, with its own home, login and
history. What else makes a box one box is in ADR 0005.

One home for two products is refused: a hostile grok session would see
a shared `~/.codex/auth.json`.

How each product is launched (its command, where it reads instructions,
how it saves a login, its first-run answers) lives in wormhole's product
table. Skills, plugins and MCP servers stay in the role's preflight hook,
which branches on `WORMHOLE_RUN` and calls each CLI's own commands.

Considered and rejected: modelling MCP, skills and plugins in wormhole,
which would be a copy that lags behind CLIs it does not control;
`[agents.claude]` tables that put one image and two logins into one
home; an `--agent` flag that skips the role's hook and needs a setup
system of its own.
