//! `wormhole help`: the whole tool on one page. The command table here is
//! the only list of commands wormhole has: the page and every usage line
//! render from it, and a test pins it against the binary's dispatch.

pub struct Line {
    pub name: &'static str,
    pub args: &'static str,
    pub blurb: &'static str,
}

const START: &[Line] = &[
    Line {
        name: "doctor",
        args: "",
        blurb: "can this host run boxes? run this first",
    },
    Line {
        name: "init",
        args: "",
        blurb: "write a wormhole.toml here; never over one already there",
    },
    Line {
        name: "box",
        args: "",
        blurb: "run the agent in this folder",
    },
];

const BOXES: &[Line] = &[
    Line {
        name: "box",
        args: "[--new] [--as NAME]",
        blurb: "start one; bare `box` resumes the last free one",
    },
    Line {
        name: "box",
        args: "--id ID|NAME",
        blurb: "that exact box, whenever",
    },
    Line {
        name: "box",
        args: "--role NAME|DIR|REF",
        blurb: "use a role instead of ./wormhole.toml",
    },
    Line {
        name: "box",
        args: "--run CLI",
        blurb: "claude/codex/grok/kilo/gemini/agy; omit to pick",
    },
    Line {
        name: "box",
        args: "-- CMD...",
        blurb: "your command in the box instead of the agent",
    },
    Line {
        name: "box",
        args: "--credentials MODE",
        blurb: "its login this once: none, copy or share",
    },
    Line {
        name: "box",
        args: "--env N[=V]",
        blurb: "declare a variable; bare N is the host's",
    },
    Line {
        name: "ps",
        args: "[--all | ID|NAME]",
        blurb: "what runs; --all every box; one box, in full",
    },
    Line {
        name: "attach",
        args: "ID|NAME [-- CMD...]",
        blurb: "a shell in a running box, or CMD",
    },
    Line {
        name: "attach",
        args: "ID|NAME --env N[=V]",
        blurb: "the same, with a variable set",
    },
    Line {
        name: "stop",
        args: "ID|NAME",
        blurb: "end it; the home is kept for the next start",
    },
    Line {
        name: "rename",
        args: "ID|NAME NEW",
        blurb: "name it, without starting it",
    },
    Line {
        name: "reset",
        args: "ID|NAME",
        blurb: "keep the box, empty its home",
    },
    Line {
        name: "remove",
        args: "ID|NAME...",
        blurb: "take boxes away for good",
    },
];

const ROLES: &[Line] = &[
    Line {
        name: "role add",
        args: "DIR [--as NAME]",
        blurb: "install a role you wrote; symlinked, not copied",
    },
    Line {
        name: "role add",
        args: "URL@SHA [--as NAME]",
        blurb: "one from git, pinned; shows the recipe and asks",
    },
    Line {
        name: "role list",
        args: "",
        blurb: "what is installed, and whether it can start",
    },
    Line {
        name: "role show",
        args: "NAME|DIR",
        blurb: "the whole recipe, without installing it",
    },
    Line {
        name: "role remove",
        args: "NAME",
        blurb: "take the name back; your directory is left alone",
    },
];

const REST: &[Line] = &[
    Line {
        name: "build",
        args: "[--role NAME|DIR|REF]",
        blurb: "build the image now, not on start",
    },
    Line {
        name: "gc",
        args: "[--delete [--unreferenced]]",
        blurb: "the store, and what of it can go",
    },
    Line {
        name: "secret",
        args: "list|set NAME|remove NAME",
        blurb: "values `ask` keeps, shared by boxes",
    },
    Line {
        name: "ssh",
        args: "list|trust|default|add|remove|grant",
        blurb: "manage SSH hosts and box grants",
    },
    Line {
        name: "version",
        args: "",
        blurb: "which wormhole this is",
    },
    Line {
        name: "help",
        args: "",
        blurb: "this page",
    },
];

/// Every `wormhole ssh` form, in the order the CLI reads them.
const SSH_ACTIONS: &[Line] = &[
    Line {
        name: "ssh",
        args: "list",
        blurb: "hosts in ~/.ssh/config and ssh.toml, with trust and default",
    },
    Line {
        name: "ssh",
        args: "trust ALIAS",
        blurb: "scan a host key, show its fingerprint, then trust it",
    },
    Line {
        name: "ssh",
        args: "default ALIAS",
        blurb: "toggle whether every box may sign in to it",
    },
    Line {
        name: "ssh",
        args: "add [USER@]HOST[:PORT]",
        blurb: "add a host that is not in ~/.ssh/config",
    },
    Line {
        name: "ssh",
        args: "remove ALIAS",
        blurb: "remove a custom host and its default",
    },
    Line {
        name: "ssh",
        args: "grant BOX [ALIAS...]",
        blurb: "set the hosts one box may sign in to; none clears it",
    },
];

fn lines() -> impl Iterator<Item = &'static Line> {
    [START, BOXES, ROLES, REST].into_iter().flatten()
}

/// Every line of one command, with its detailed forms where a command
/// has subcommands.
fn lines_for(command: &str) -> Vec<&'static Line> {
    if command == "ssh" {
        return SSH_ACTIONS.iter().collect();
    }
    lines()
        .filter(|line| {
            line.name == command
                || line
                    .name
                    .strip_prefix(command)
                    .is_some_and(|rest| rest.starts_with(' '))
        })
        .collect()
}

/// One command's own help, or `None` for a name the tool does not know.
pub fn command_page(command: &str) -> Option<String> {
    let found = lines_for(command);
    if found.is_empty() {
        return None;
    }
    let left = |line: &Line| {
        if line.args.is_empty() {
            format!("wormhole {}", line.name)
        } else {
            format!("wormhole {} {}", line.name, line.args)
        }
    };
    let width = found
        .iter()
        .map(|line| left(line).chars().count())
        .max()
        .unwrap_or(0);
    let mut out = format!("wormhole {command}\n\n");
    for line in found {
        let spelled = left(line);
        let pad = width - spelled.chars().count();
        out.push_str(&format!("  {spelled}{:pad$}  {}\n", "", line.blurb));
    }
    out.push('\n');
    out.push_str(MORE);
    out.push('\n');
    Some(out)
}

/// The first word of every command: what the binary's dispatch must answer to.
pub fn verbs() -> std::collections::BTreeSet<&'static str> {
    lines()
        .filter_map(|line| line.name.split(' ').next())
        .collect()
}

pub fn usage(command: &str) -> String {
    let spelled: Vec<String> = lines_for(command)
        .into_iter()
        .map(|line| {
            format!("wormhole {} {}", line.name, line.args)
                .trim_end()
                .to_owned()
        })
        .collect();
    if spelled.is_empty() {
        return USAGE.to_owned();
    }
    format!("usage: {}", spelled.join("\n       "))
}

pub const USAGE: &str = "usage: wormhole <command> [args]";

/// The last line of every refusal.
pub const MORE: &str = "run `wormhole help` for the whole tool on one page";

const HEAD: &str = r#"wormhole — run a coding agent in a box that sees one folder of yours and
nothing else of your machine. No daemon, no root, no container runtime.

USAGE
  wormhole                      the panel: every box, pick one
  wormhole COMMAND [args]

FIRST RUN
"#;

const WHAT_A_BOX_IS: &str = r#"
A BOX
  Its own $HOME, kept between runs: history, logins, installed tools. The
  root is a fresh copy of the image, deleted on exit — nothing outside
  $HOME survives. One folder holds as many boxes as you make; `--as`
  names one, and id or name work everywhere a box is taken. --id starts a
  role's box in any folder; resume = "anywhere" lets a bare `box` do it.

"#;

const AFTER_BOXES: &str = r#"
  A variable reaches a box only when declared: [env], or --env N[=V].
  Attach refreshes declared ones — your export wins, fixed never moves.
  ask = true prompts once, masked, and keeps the answer for every box.
  Its network is its own, the internet only; network = "host" gives it yours.
  Its login is yours to pick: none (a clean home, /login in the box),
  copy (yours, copied in once), share (your file, bound read-write).

MANIFEST
  ./wormhole.toml is the whole recipe: the box gets only what it names.
  A new or changed one asks once. An [image] change rebuilds on start.

  version = 1

  [image]
  base = "https://.../rootfs.tar.gz"
  base_sha256 = "<64 hex>"          # checked before anything is extracted
  packages = ["git", "nodejs"]      # pacman, once, when the image is built
  build = ["npm i -g some-tool"]    # shell lines, in order, as root

  [[image.artifact]]                # a file fetched on the HOST and proved
  url = "https://.../tool.tgz"      # by its digest, then handed to the
  sha256 = "<64 hex>"               # build read-only. The box opens no
  into = "/tmp/tool.tgz"            # connection for it

  [agent]
  run = "claude"                    # one CLI, or a list to pick from:
  # run = ["claude", "codex", "grok", "kilo", "gemini", "agy"]
  model = "claude-opus-5"           # the way this agent reads a model
  instructions = "ROLE.md"          # added to the built-in instructions
  preflight = "hooks/setup.sh"      # runs in the box before the agent
  rules = "rules"                   # read on demand; ~/rules in the box
  resume = "anywhere"               # one box for every folder; default "here"

  [access]                          # baseline: this folder, no login
  credentials = "none"              # or "copy" / "share" — see above
  dns = "1.1.1.1"                   # absent: the host's own resolver
  host_ca = true                    # trust what the host trusts (TLS)
  grants = ["~/some/path"]          # more host paths, read-only
  ssh = { key = "~/.ssh/id_ed25519", hosts = ["github.com"] }  # key stays here

  [env.SOME_VAR]                    # TERM and friends are built in
  fixed = "1"                       # the box cannot override this
  # default = ""                    # host's value wins when it has one
  # ask = true                      # asked once, kept for every box, masked

  [runtime]
  rootfs = "copy"                   # "readonly": no copy, faster, no installs

MAKE A ROLE
  The same manifest, kept outside the tree, so one recipe serves any folder.

  # myrole/wormhole.toml    the manifest above
  # myrole/ROLE.md          extra instructions for the agent   (optional)
  # myrole/hooks/setup.sh   runs in the box before the agent   (optional)
  # myrole/rules/rust.md    one subject per file, at ~/rules in the box
  wormhole role add ./myrole --as mine
  wormhole box --role mine [--run grok]  # pick which CLI; --run skips the pick

  Rules are not read at start: ROLE.md names each file and the work that
  calls for it. Edit the role; ~/rules is a copy remade on every start.
  A role is where it comes from, not what you typed; each product is a box.

"#;

const HOOK: &str = r#"
THE HOOK
  hooks/setup.sh runs in the box before the agent; WORMHOLE_RUN names its
  product. Set that one up in $HOME, never the cwd: that is your workspace.
  case "$WORMHOLE_RUN" in       # names differ; MCP at user scope, every folder
    claude) skills=claude-code; claude mcp add -s user name -- npx -y an-mcp ;;
    gemini) skills=gemini-cli; gemini mcp add -s user name npx -y an-mcp ;;
    agy) exit 0 ;;             # launch an already installed Antigravity CLI
    codex | grok | kilo) skills=$WORMHOLE_RUN
      "$WORMHOLE_RUN" mcp add name -- npx -y an-mcp ;;
  esac
  npx -y skills add owner/repo --skill '*' -a "$skills" -g --yes
  [ "$WORMHOLE_RUN" = claude ] && claude plugin install name@marketplace

  An extra that fails warns; exit 1 only for a missing CLI: it stops the box.
  No secrets here, use [env] ask. Extras live in $HOME: once, behind a stamp.
"#;

const UPDATE: &str = r#"
MOVE THE AGENT'S VERSION
  Pinned in the image, moving it is an edit and a rebuild; an agent that
  updates itself writes into a root deleted on exit, so turn that off
  with [env.DISABLE_UPDATES] fixed = "1" and let the pin decide.

  1. edit the [[image.artifact]] url and sha256 to the new version
  2. wormhole build                        # or let the next start do it
  3. wormhole stop ID                      # it keeps its old root until
     wormhole box --id ID                  # this, which applies the change
  4. wormhole gc --delete --unreferenced   # give the old image back

  Or keep it in the home: a preflight hook installing the agent into
  ~/.local/bin (first on the box's PATH) has the latest on every start.

MORE
"#;

const TAIL: &str = r#"
DISK
  wormhole gc removes only what it can prove. dead: --delete takes it.
  unreferenced — no box here starts from it — needs --unreferenced too.
  unproven (a recipe is unreadable) and live stay. A size is what it frees.

WHERE THINGS ARE
  ./wormhole.toml                   this folder's recipe
  ~/.config/wormhole/roles/         installed roles
  ~/.config/wormhole/secrets.toml   what `ask` kept; yours, 0600
  ~/.local/share/wormhole/homes/    one kept $HOME per box
  ~/.local/share/wormhole/records/  where each box ran, its role and name
  ~/.local/share/wormhole/images/   built images, by recipe digest

EXIT  0 did it  ·  1 refused, and said why  ·  2 the command was wrong
Full guide: https://naborka.github.io/wormhole
"#;

/// The panel's tabs come from the same list the panel renders, so the page
/// cannot say five when there are six.
fn panel_section() -> String {
    let tabs: Vec<&str> = crate::tui::Tab::ALL.iter().map(|tab| tab.title()).collect();
    format!(
        "PANEL   (bare `wormhole`)\n  {} tabs (`tab`): {}. `?` lists that\n  tab's keys, `/` filters, `:` runs any command here. x and r ask, y is yes.\n  Enter joins a running box, or asks an idle one which folder to start in.\n\n",
        tabs.len(),
        tabs.join(", ")
    )
}

pub fn page() -> String {
    let mut out = String::from(HEAD);
    section(&mut out, START);
    out.push_str(WHAT_A_BOX_IS);
    section(&mut out, BOXES);
    out.push_str(AFTER_BOXES);
    out.push_str(&panel_section());
    section(&mut out, ROLES);
    out.push_str(HOOK);
    out.push_str(UPDATE);
    section(&mut out, REST);
    out.push_str(TAIL);
    out
}

fn section(out: &mut String, lines: &[Line]) {
    let left = |line: &Line| {
        if line.args.is_empty() {
            line.name.to_owned()
        } else {
            format!("{} {}", line.name, line.args)
        }
    };
    let width = lines.iter().map(|line| left(line).chars().count()).max();
    let Some(width) = width else { return };
    for line in lines {
        let spelled = left(line);
        let pad = width - spelled.chars().count();
        out.push_str(&format!("  {spelled}{:pad$}  {}\n", "", line.blurb));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_fits_a_terminal_and_a_context_window() {
        let page = page();
        let lines: Vec<&str> = page.lines().collect();
        assert!(lines.len() <= 160, "{} lines is too long", lines.len());
        for line in &lines {
            assert!(
                line.chars().count() <= 80,
                "{} columns: {line:?}",
                line.chars().count()
            );
        }
    }

    #[test]
    fn a_usage_is_every_way_the_page_spells_the_command() {
        assert_eq!(usage("init"), "usage: wormhole init");
        let boxes = usage("box");
        for spelled in [
            "usage: wormhole box\n",
            "       wormhole box --id ID|NAME\n",
            "wormhole box --env N[=V]",
            "wormhole box --credentials MODE",
        ] {
            assert!(
                boxes.contains(spelled),
                "{spelled:?} missing from:\n{boxes}"
            );
        }
        assert!(!boxes.contains("attach"), "{boxes}");
        assert_eq!(usage("role").lines().count(), 5);
        assert_eq!(usage("attach").lines().count(), 2);
        assert_eq!(
            usage("frobnicate"),
            USAGE,
            "a command nobody listed gets the general shape"
        );
    }

    #[test]
    fn the_page_lists_every_tab_the_panel_has() {
        let page = page();
        for tab in crate::tui::Tab::ALL {
            assert!(
                page.contains(tab.title()),
                "the page never names the {} tab",
                tab.title()
            );
        }
        assert!(
            page.contains(&format!("{} tabs", crate::tui::Tab::ALL.len())),
            "the page does not say how many tabs there are"
        );
    }

    #[test]
    fn each_command_prints_its_own_help() {
        let boxed = command_page("box").expect("box help");
        for line in [
            "wormhole box --role NAME|DIR|REF",
            "wormhole box --credentials MODE",
            "wormhole box --env N[=V]",
        ] {
            assert!(boxed.contains(line), "{line:?} missing from:\n{boxed}");
        }
        let ssh = command_page("ssh").expect("ssh help");
        for line in [
            "wormhole ssh list",
            "wormhole ssh trust ALIAS",
            "wormhole ssh default ALIAS",
            "wormhole ssh add [USER@]HOST[:PORT]",
            "wormhole ssh remove ALIAS",
            "wormhole ssh grant BOX [ALIAS...]",
        ] {
            assert!(ssh.contains(line), "{line:?} missing from:\n{ssh}");
        }
        assert_eq!(command_page("frobnicate"), None);
    }

    #[test]
    fn the_page_answers_what_people_arrive_asking() {
        let page = page();
        for topic in [
            "wormhole.toml",
            "[[image.artifact]]",
            "role add",
            "DISABLE_UPDATES",
            "gc --delete --unreferenced",
            "~/.local/share/wormhole/homes/",
            "unreferenced",
            "--run",
            "pick which CLI",
            "WORMHOLE_RUN",
            "~/rules",
            "claude-code",
            "-g",
            "mcp add",
            "network = \"host\"",
        ] {
            assert!(page.contains(topic), "the page never mentions {topic:?}");
        }
    }

    #[test]
    fn the_page_offers_every_product() {
        let page = page();
        let products: Vec<&str> = crate::product::names().collect();
        let example = format!("[\"{}\"]", products.join("\", \""));
        assert!(page.contains(&example), "no {example} in the manifest");
        for product in &products {
            assert!(HOOK.contains(product), "the hook has no {product} branch");
            assert!(
                page.lines()
                    .any(|line| line.contains("--run") && line.contains(product)),
                "no --run line names {product}"
            );
        }
    }

    #[test]
    fn a_refusal_points_at_the_page_instead_of_reprinting_it() {
        assert_eq!(USAGE.lines().count(), 1, "{USAGE}");
        assert_eq!(MORE.lines().count(), 1, "{MORE}");
        assert!(MORE.contains("wormhole help"), "{MORE}");
        // The binary tells a usage answer from a sentence by this prefix.
        assert!(USAGE.starts_with("usage:"), "{USAGE}");
    }

    #[test]
    fn a_section_lines_its_blurbs_up() {
        let mut out = String::new();
        section(
            &mut out,
            &[
                Line {
                    name: "ps",
                    args: "",
                    blurb: "short",
                },
                Line {
                    name: "attach",
                    args: "ID|NAME",
                    blurb: "long",
                },
            ],
        );
        let column = |blurb: &str| {
            out.lines()
                .find(|line| line.ends_with(blurb))
                .map(|line| line.len() - blurb.len())
                .expect("the row")
        };
        assert_eq!(column("short"), column("long"), "{out}");
    }
}
