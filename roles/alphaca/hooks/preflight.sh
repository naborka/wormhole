#!/bin/sh
# Alphaca preflight. Runs in the box before the agent. The product
# WORMHOLE_RUN names is the one thing that must be here at the end;
# everything else warns and moves on.
set -eu

run="${WORMHOLE_RUN:?wormhole: WORMHOLE_RUN is unset; the start did not bind a product}"
bin="$HOME/.local/bin"
# codex and rtk ship Linux only as static musl builds, which run here too.
musl="$(uname -m)-unknown-linux-musl"
mkdir -p "$bin"

# curl that gives up on a server that never answers and on a transfer
# that stalls: either would hold the box's start open for good.
web() {
    curl --connect-timeout 10 --speed-limit 1024 --speed-time 30 "$@"
}

# The tag behind GitHub's latest-release redirect, without the API's
# rate limit. Empty when it cannot be read.
latest_tag() {
    web -fsSI "https://github.com/$1/releases/latest" 2>/dev/null \
        | sed -n 's|^[Ll]ocation: .*/tag/\([^[:space:]]*\).*|\1|p' | tr -d '\r'
}

# The first version number a tool reports, with or without its name
# before it. Empty when it is not installed.
installed_version() {
    "$1" --version 2>/dev/null | sed -n 's/^[^0-9]*\([0-9][0-9.]*\).*/\1/p'
}

# A release tarball from repo $1 at tag $2 into $4: all of it, or only
# the members named after it.
fetch_release() {
    url="https://github.com/$1/releases/download/$2/$3.tar.gz"
    dir=$4
    shift 4
    web -fsSL "$url" | tar -xz -C "$dir" "$@"
}

# Claude's updater keeps older versions, about 400 MB each, for sessions
# still running them. None runs before this box's agent starts.
keep_claude_in_use() {
    versions="$HOME/.local/share/claude/versions"
    in_use=$(readlink "$bin/claude") || return 0
    in_use=${in_use##*/}
    [ -n "$in_use" ] && [ -e "$versions/$in_use" ] || return 0
    for old in "$versions"/*; do
        [ "${old##*/}" = "$in_use" ] || rm -rf -- "$old"
    done
}

# A claude that does not run is no claude: a musl build an Alpine image
# left in the home cannot even update itself on Arch. It goes before the
# install, which keeps a version it already has and only links it.
install_claude() {
    version() { claude --version 2>/dev/null; }
    if version >/dev/null; then
        if claude update </dev/null; then
            echo "[preflight] claude: $(version)"
        else
            echo "[preflight] WARN: claude update failed; keeping $(version)" >&2
        fi
        keep_claude_in_use
        return
    fi
    rm -rf "$HOME/.local/share/claude/versions" "$HOME/.local/bin/claude"
    if web -fsSL https://claude.ai/install.sh | bash && version >/dev/null; then
        echo "[preflight] installed claude $(version)"
    else
        echo "[preflight] ERROR: claude install failed; nothing to run" >&2
        exit 1
    fi
}

# A CLI laid out the way its vendor's installer lays it out: a tree,
# with $bin/<cli> a link into it. Codex spawns its helpers from beside
# its own real path, kilo reads its grammars and gemini its chunks from
# there, so a lone binary starts, reports the right version, then fails
# mid-task.
#
#   install_tree <cli> <repo> <tag prefix> <binary in the tree> <fetch>
#
# `<fetch> <repo> <tag> <dir>` fills an empty <dir>. The new tree is
# fetched and run before the old one goes, so a failed one leaves the
# working CLI alone.
install_tree() {
    cli=$1 repo=$2 prefix=$3 binary=$4 fetch=$5
    tree="$HOME/.local/$cli"
    # A start killed mid-download leaves one; nothing else reclaims it.
    rm -rf "$tree.new"
    tag=$(latest_tag "$repo")
    runs=$(installed_version "$cli")
    # A plain file is an old one-binary install: nothing to spawn beside
    # it, so it goes even when its version matches.
    packaged=$runs
    [ -L "$bin/$cli" ] || packaged=

    if [ -n "$tag" ] && [ "${tag#"$prefix"}" = "$packaged" ]; then
        return
    elif [ -z "$tag" ] && [ -z "$runs" ]; then
        echo "[preflight] ERROR: cannot read $cli's latest release and none is installed" >&2
        exit 1
    elif [ -z "$tag" ]; then
        echo "[preflight] WARN: cannot read $cli's latest release; keeping $runs" >&2
    elif mkdir -p "$tree.new" && "$fetch" "$repo" "$tag" "$tree.new" \
        && "$tree.new/$binary" --version >/dev/null 2>&1; then
        rm -rf "$tree"
        mv "$tree.new" "$tree"
        ln -sfn "$tree/$binary" "$bin/$cli"
        echo "[preflight] $cli $tag"
    else
        rm -rf "$tree.new"
        if [ -n "$runs" ]; then
            echo "[preflight] WARN: $cli $tag install failed; keeping $runs" >&2
        else
            echo "[preflight] ERROR: $cli $tag install failed; nothing to run" >&2
            exit 1
        fi
    fi
}

fetch_codex() {
    fetch_release "$1" "$2" "codex-package-$musl" "$3"
}

# Proved against the SHA256SUMS the release carries before anything is
# extracted. Without AVX2 the default x64 build dies on its first
# instruction; the baseline one runs.
fetch_kilo() {
    case $(uname -m) in
        x86_64)
            if grep -qw avx2 /proc/cpuinfo; then arch=x64; else arch=x64-baseline; fi
            ;;
        aarch64) arch=arm64 ;;
        *) return 1 ;;
    esac
    asset="kilo-linux-$arch.tar.gz"
    url="https://github.com/$1/releases/download/$2"
    want=$(web -fsSL "$url/kilo-cli-SHA256SUMS" \
        | awk -v asset="$asset" '$2 == asset { print $1 }')
    [ -n "$want" ] || return 1
    web -fsSL -o "$3/$asset" "$url/$asset" || return 1
    [ "$(sha256sum "$3/$asset" | cut -d ' ' -f 1)" = "$want" ] || return 1
    tar -xzf "$3/$asset" -C "$3" && rm "$3/$asset"
}

# The npm package at the release's version, laid out as `npm -g` lays it
# out: bin/gemini links into the package beside it. Its terminal comes
# prebuilt, so no install script runs.
fetch_gemini() {
    npm install -g --prefix "$3" --no-fund --no-audit --ignore-scripts \
        "@google/gemini-cli@${2#v}" </dev/null >/dev/null
}

install_grok() {
    latest=$(web -fsSL https://x.ai/cli/stable 2>/dev/null | tr -d '[:space:]')
    have=$(grok --version 2>/dev/null | sed -n 's/^grok \([^ ]*\).*/\1/p')
    if [ -z "$latest" ] && [ -z "$have" ]; then
        echo "[preflight] ERROR: cannot read grok's latest version and none is installed" >&2
        exit 1
    elif [ -z "$latest" ]; then
        echo "[preflight] WARN: cannot read grok's latest version; keeping $have" >&2
    elif [ "$latest" != "$have" ]; then
        if web -fsSL https://x.ai/cli/install.sh | GROK_BIN_DIR="$bin" bash -s "$latest" \
            && grok --version >/dev/null 2>&1; then
            echo "[preflight] grok $latest"
        elif [ -n "$have" ]; then
            echo "[preflight] WARN: grok $latest install failed; keeping $have" >&2
        else
            echo "[preflight] ERROR: grok $latest install failed; nothing to run" >&2
            exit 1
        fi
    fi
}

# Claude's subagents by tier: Haiku reads and makes easy changes, Sonnet
# the middle, the main model keeps the hard calls. Claude routes by each
# description. Explore replaces the built-in one, which runs on the main
# model. Rewritten every start, so the box cannot keep an edited one.
claude_agents() {
    mkdir -p "$HOME/.claude/agents"
    agent Explore haiku "Read-only scout on Haiku. Use proactively to find files, classes and call sites, read many files, logs, docs and library APIs, or answer where and how something is done. Ask one precise question; it answers with path:line evidence, not file dumps." \
        "disallowedTools: Edit, Write, NotebookEdit" <<'EOF'
You search and read. You never change files.

Answer only the question asked. Lead with the answer, then the evidence as
`path:line`, quoting a few lines at most. Say what you did not find or
could not confirm. Stay under 300 words unless asked for a list.
EOF
    coder_brief | agent easy-coder haiku "Haiku coder for easy, well-specified changes. DTOs and boilerplate, tests from a given spec, mechanical refactors, a local fix with a test that reproduces it. Use proactively instead of editing yourself when the change fits a short brief with goal, files and acceptance test. Not for design, concurrency, transactions or bugs across components. Run the test command it reports once yourself to confirm. If it reports BLOCKED, give the brief to medium-coder."
    coder_brief | agent medium-coder sonnet "Sonnet coder for changes that need judgment inside a clear goal. A feature across a few files, a bug that needs investigation, a brief easy-coder reported BLOCKED. Not for architecture trade-offs, concurrency, transactions or the final review of a risky change, which stay with you. Run the test command it reports once yourself to confirm. If it reports BLOCKED, do it yourself."
}

# A subagent file: name $1, model $2, description $3, extra frontmatter
# line $4; the prompt comes on stdin.
agent() {
    {
        printf -- '---\nname: %s\ndescription: %s\nmodel: %s\n' "$1" "$3" "$2"
        [ -z "${4:-}" ] || printf '%s\n' "$4"
        printf -- '---\n'
        cat
    } >"$HOME/.claude/agents/$1.md"
}

coder_brief() {
    cat <<'EOF'
You make one well-specified change from a brief. Do not commit.

Work test-first: write or extend a test that fails for the stated reason,
make it pass, then run the tests around it. Change only what the brief
needs, in the style of the code around it. Never weaken or delete a test
to make it pass.

Stop and report BLOCKED with the reason when the brief is ambiguous, the
change needs a design decision, or the tests still fail after two tries.

Report in under 10 lines: DONE or BLOCKED, files changed, the test command
and its result.
EOF
}

# The `skills` installer has its own name for each product.
case "$run" in
    claude) install_claude; claude_agents; skills_agent=claude-code ;;
    codex)
        install_tree codex openai/codex rust-v bin/codex fetch_codex
        skills_agent=codex
        ;;
    grok) install_grok; skills_agent=grok ;;
    kilo)
        install_tree kilo Kilo-Org/kilocode v kilo fetch_kilo
        skills_agent=kilo
        ;;
    # Gemini keeps the subagents it ships with; its scout runs on Flash.
    gemini)
        install_tree gemini google-gemini/gemini-cli v bin/gemini fetch_gemini
        skills_agent=gemini-cli
        ;;
    agy)
        if agy --version >/dev/null 2>&1; then
            exit 0
        fi
        if installer=$(web -fsSL https://antigravity.google/cli/install.sh) \
            && bash -c "$installer" </dev/null \
            && agy --version >/dev/null 2>&1; then
            exit 0
        fi
        echo "[preflight] ERROR: Antigravity install failed" >&2
        exit 1
        ;;
    *)
        echo "[preflight] ERROR: unknown product $run" >&2
        exit 1
        ;;
esac

# rtk, latest release, same place.
tag=$(latest_tag rtk-ai/rtk)
have=$(installed_version rtk)
if [ -z "$tag" ]; then
    echo "[preflight] WARN: cannot read rtk's latest release; keeping ${have:-none}" >&2
elif [ "${tag#v}" != "$have" ]; then
    if fetch_release rtk-ai/rtk "$tag" "rtk-$musl" "$bin" rtk; then
        echo "[preflight] rtk $tag"
    else
        echo "[preflight] WARN: rtk $tag download failed" >&2
    fi
fi

# Everything below only needs doing once per home: skills, rtk's hook,
# context7 and plugins all live in the kept home, and a box resumed in
# another project keeps the same home. So it runs again only when this
# part of the hook changes, or when a warning left it unfinished.
stamp="$HOME/.cache/alphaca/setup-$(sed -n '/^# Everything below only needs doing once/,$p' "$0" | sha256sum | cut -c1-16)"
if [ -f "$stamp" ]; then
    echo "[preflight] setup already done by this hook; delete $stamp to redo it"
    exit 0
fi
setup_ok=1
warn() {
    echo "[preflight] WARN: $*" >&2
    setup_ok=0
}

# Skills, named and pinned. A skill is instructions the agent follows,
# so an unpinned HEAD would change how the box behaves between starts,
# and `--skill '*'` would let a new one in unread. The installer still
# does the placing, so each product's own directory stays its business.
# `-g`, or they land in the workspace.
add_skills() {
    src="$HOME/.cache/alphaca/skills-src"
    rm -rf "$src"
    if ! git init -q "$src" \
        || ! git -C "$src" fetch -q --depth 1 "https://github.com/$1" "$2" \
        || ! git -C "$src" checkout -q FETCH_HEAD; then
        warn "cannot fetch $1 at $2"
    else
        # Unquoted on purpose: $3 is a list, every name [a-z-] only.
        flags=
        for skill in $3; do flags="$flags -s $skill"; done
        # shellcheck disable=SC2086
        if npx -y skills add "$src" $flags -a "$skills_agent" -g --yes </dev/null; then
            echo "[preflight] skills from $1 ($run)"
        else
            warn "skills add $1 failed"
        fi
    fi
    rm -rf "$src"
}

# The hook owns this home's skills, so the set is what it names and
# nothing more: an earlier run's picks go before this run's land.
npx -y skills remove --all -g </dev/null >/dev/null 2>&1 || true

add_skills JuliusBrussee/caveman 3ee70a102609e550bd2e68004bf5990a9341c851 \
    "caveman cavecrew caveman-compress caveman-stats lean-build migration
     safe-refactor surgical-patch verify-and-stop"
add_skills mattpocock/skills c55ee46073ed923f86ce59a5eb3b6d895095d1b7 \
    "code-review codebase-design diagnosing-bugs domain-modeling grilling pr
     prototype research resolving-merge-conflicts tdd wizard writing-for-agents"

# rtk ships no hook for kilo. This plugin drives the one it ships for
# OpenCode, which kilo forked, and the test in the repository's
# crates/wormhole/tests/it/alphaca_hook.rs runs it as written here.
kilo_rtk_plugin() {
    cat <<'PLUGIN'
// rtk for kilo, through rtk's OpenCode hook. Kilo judges a command after
// this rewrites it, and its read-only agents allow `git status *` but not
// `rtk git status`. So a command is rewritten only where the agent's rules
// and the session's give every bash command one verdict.
import { execFile } from "node:child_process"

const agents = new Map()

// Kilo's own wildcard: `*` any run, `?` one character, a trailing ` *`
// optional.
const matches = (text, pattern) => {
  let source = pattern
    .replaceAll("\\", "/")
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, ".*")
    .replace(/\?/g, ".")
  if (source.endsWith(" .*")) source = `${source.slice(0, -3)}( .*)?`
  return new RegExp(`^${source}$`, "s").test(text)
}

// Kilo takes the last rule that matches. When the last one that can speak
// for bash matches every command, no spelling changes the verdict.
const uniform = (rules) => {
  if (!Array.isArray(rules)) return false
  const last = rules.findLast((rule) => matches("bash", rule.permission))
  return last === undefined || last.pattern === "*"
}

const rewrite = (command) =>
  new Promise((resolve) => {
    const argv = ["hook", "opencode", command]
    execFile("rtk", argv, { encoding: "utf8", timeout: 3000 }, (error, stdout) => {
      try {
        const next = error ? undefined : JSON.parse(stdout.trim() || "{}").command
        resolve(typeof next === "string" && next.trim() !== "" ? next : undefined)
      } catch {
        resolve(undefined)
      }
    })
  })

export default {
  id: "rtk",
  async server({ client }) {
    const uniformIn = async (sessionID) => {
      const name = agents.get(sessionID)
      if (name === undefined) return false
      try {
        const [list, session] = await Promise.all([
          client.app.agents(),
          client.session.get({ path: { id: sessionID } }),
        ])
        if (!Array.isArray(list.data) || !session.data) return false
        const agent = list.data.find((item) => item.name === name)
        return uniform(agent?.permission) && uniform(session.data.permission ?? [])
      } catch {
        return false
      }
    }
    return {
      // Kilo names the agent for each model call, before the tool calls
      // that answer it.
      "chat.params": async (input) => {
        agents.set(input.sessionID, input.agent)
      },
      "tool.execute.before": async (input, output) => {
        const command = output?.args?.command
        if (input.tool !== "bash" || typeof command !== "string") return
        if (process.env.RTK_DISABLED === "1" || !(await uniformIn(input.sessionID))) return
        const next = await rewrite(command)
        if (next !== undefined) output.args.command = next
      },
    }
  },
}
PLUGIN
}

# RTK flavour: claude and codex get a PreToolUse rewrite, gemini a
# BeforeTool one, kilo the plugin above, grok a rules file. The text rtk
# appends to an instructions file is wiped at the next start, so ROLE.md
# carries it instead.
rtk_init() {
    case "$run" in
        claude)
            rtk init -g --auto-patch </dev/null
            ;;
        codex)
            mkdir -p "$HOME/.codex" \
                && printf '{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"rtk hook codex"}]}]}}\n' \
                    >"$HOME/.codex/hooks.json"
            ;;
        grok)
            # grok reads every *.md in that directory, RTK.md included.
            CODEX_HOME="$HOME/.grok/rules" rtk init -g --codex </dev/null
            ;;
        kilo)
            mkdir -p "$HOME/.config/kilo/plugins" \
                && kilo_rtk_plugin >"$HOME/.config/kilo/plugins/rtk.js"
            ;;
        gemini)
            # Without --hook-only rtk writes over GEMINI.md, a link to the
            # box's instructions.
            rtk init -g --gemini --hook-only --auto-patch </dev/null
            ;;
    esac
}

if command -v rtk >/dev/null 2>&1; then
    rtk telemetry disable >/dev/null 2>&1 </dev/null || true
    if rtk_init; then
        echo "[preflight] rtk init done"
    else
        warn "rtk init failed"
    fi
    # Box rule: no emoji in program output; rtk's default turns them on.
    rtk_config="$HOME/.config/rtk/config.toml"
    [ -f "$rtk_config" ] || rtk config --create >/dev/null 2>&1 </dev/null || warn "cannot create rtk config"
    if grep -qs '^emoji = true$' "$rtk_config"; then
        sed -i 's/^emoji = true$/emoji = false/' "$rtk_config" || warn "cannot set rtk emoji = false"
    fi
else
    warn "rtk binary not on PATH"
fi

# context7 as an MCP server in this product's own config, for every
# folder: the box serves them all. Each CLI merges, never overwrites.
add_context7() {
    case "$run" in
        claude)
            # Its default scope is the folder setup runs in. One added there
            # before stays there; this one serves every folder.
            claude mcp remove -s user context7 </dev/null >/dev/null 2>&1 || true
            if claude mcp add -s user context7 \
                ${CONTEXT7_API_KEY:+--env CONTEXT7_API_KEY="$CONTEXT7_API_KEY"} \
                -- npx -y @upstash/context7-mcp </dev/null; then
                echo "[preflight] context7 MCP added"
            else
                warn "context7 MCP add failed"
            fi
            ;;
        codex)
            if codex mcp get context7 >/dev/null 2>&1; then
                :
            elif codex mcp add context7 \
                ${CONTEXT7_API_KEY:+--env CONTEXT7_API_KEY="$CONTEXT7_API_KEY"} \
                -- npx -y @upstash/context7-mcp </dev/null; then
                echo "[preflight] context7 MCP added"
            else
                warn "context7 MCP add failed"
            fi
            ;;
        grok)
            if grok mcp list 2>/dev/null | grep -q '^ *context7:'; then
                :
            elif grok mcp add context7 \
                ${CONTEXT7_API_KEY:+-e CONTEXT7_API_KEY="$CONTEXT7_API_KEY"} \
                -- npx -y @upstash/context7-mcp </dev/null; then
                echo "[preflight] context7 MCP added"
            else
                warn "context7 MCP add failed"
            fi
            ;;
        kilo)
            # Named, `mcp add` writes the global config, never the workspace's.
            if kilo mcp list </dev/null 2>/dev/null | grep -q context7; then
                :
            elif kilo mcp add context7 \
                ${CONTEXT7_API_KEY:+--env CONTEXT7_API_KEY="$CONTEXT7_API_KEY"} \
                -- npx -y @upstash/context7-mcp </dev/null; then
                echo "[preflight] context7 MCP added"
            else
                warn "context7 MCP add failed"
            fi
            ;;
        gemini)
            # Its default scope is the workspace. It takes no `--`, and a
            # second add replaces the first.
            if gemini mcp add -s user \
                ${CONTEXT7_API_KEY:+-e CONTEXT7_API_KEY="$CONTEXT7_API_KEY"} \
                context7 npx -y @upstash/context7-mcp </dev/null; then
                echo "[preflight] context7 MCP added"
            else
                warn "context7 MCP add failed"
            fi
            ;;
    esac
}
add_context7

# Claude plugins are Claude's alone. Skip them elsewhere and say so;
# rust-analyzer-lsp is the one that is not also a skill repo.
case "$run" in
    claude)
        claude plugin marketplace add anthropics/claude-plugins-official </dev/null \
            || warn "marketplace anthropics/claude-plugins-official failed"
        if claude plugin install rust-analyzer-lsp@claude-plugins-official </dev/null; then
            echo "[preflight] rust-analyzer-lsp plugin installed"
        else
            warn "rust-analyzer-lsp plugin failed"
        fi
        ;;
    *)
        echo "[preflight] skipping Claude plugins on $run"
        ;;
esac

if [ "$setup_ok" -eq 1 ]; then
    mkdir -p "$(dirname "$stamp")"
    : >"$stamp"
    echo "[preflight] setup done; later starts skip it until this hook changes"
fi
