# Credentials

The box talks to the model service itself. The only question is what it
logs in as. Set it in the manifest, or for one
start:

```toml
[access]
credentials = "none"   # or "copy", "share"
```

```sh
wormhole box --credentials copy   # this start only; beats the manifest
```

| Mode | The box gets | Who refreshes | Your file |
|---|---|---|---|
| `none` (default) | a clean home; `/login` inside the box | the box, its own copy | never read |
| `copy` | your login files, copied in once | the box, its own copy | never written |
| `share` | your login file, mounted read-write | whoever runs next | written by the box |

## `none`

Nothing of yours is read. The agent's own login runs inside the box:
Claude Code prints a URL, you finish in a browser and paste the code
back. The box's network is its own, so a browser sent back to
`localhost` ends on a connection error: paste the code the page shows
at "Paste code here if prompted", or run `claude auth login` in the box.
Codex: `codex login --device-auth`. The login stays in that box's home. A second box is a second
login, because it is a second home.

It is the default because the box then acts as an account you chose for
it, not as you. A separate account for boxed work is the honest answer
to [what a login really carries](access.md#what-a-login-really-carries).

## `copy`

When the box's home has no login yet, your login files are copied in:

| Product | File |
|---|---|
| `claude` | `~/.claude/.credentials.json`, plus the account fields from `.claude.json` |
| `codex` | `~/.codex/auth.json` |
| `grok` | `~/.grok/auth.json` |
| `kilo` | `~/.local/share/kilo/auth.json` |
| `gemini` | `~/.gemini/oauth_creds.json`, plus which kind of login it is from `.gemini/settings.json` |

Only once. A box that already has a login keeps it, so the next start
never clobbers a token the box refreshed. From then on you and the box
hold two tokens for one account, each refreshing its own. A box never
writes your file.

## `share`

Your login file is mounted read-write at the same path in the box's
home. One login for both, and a refresh in the box lands on your
machine. The start's last line counts it as a grant, because it is one.

It only works for an agent that writes that file in place. A mounted
file cannot be replaced by a rename, so an agent that saves its login
that way would fail after the whole login. Grok is one, so `share` with
grok is refused before the box starts. Gemini renames too, but writes in
place when the rename fails, so `share` works for it.

A refresh token changes on every use. If your agent and a box refresh at
the same moment, one of them has to `/login` again. Two boxes sharing a
file have the same race. `copy` avoids it at the price of a second
token.

## What no mode allows

A box cannot widen what the login reaches; that is up to the account.
It cannot reach files beyond the workspace, its home and the grants. And
it cannot regain a capability: none are left.
