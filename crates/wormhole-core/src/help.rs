//! `wormhole help`: the whole tool on one page.
//!
//! Written to be read once and then used — by a person who has never seen
//! this tool, and by an agent that has one screenful of context to spare.
//! So: every command, the manifest that drives them, how to make a role
//! and how to move the agent's version, and nothing else.
//!
//! The command table here is the only list of commands wormhole has. The
//! page renders from it and so does the one-line usage a refusal prints,
//! and a test pins it against the dispatch in the binary — a help page
//! that has drifted from the tool is worse than none, because it is
//! believed.

/// One command, as the help lists it. `name` is the word typed after
/// `wormhole`; `args` is what may follow it.
pub struct Line {
    pub name: &'static str,
    pub args: &'static str,
    pub blurb: &'static str,
}

/// The first three things anybody runs, in the order they run them.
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
        blurb: "claude, codex, grok or kilo; omit to pick",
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
        blurb: "build the image now, not at the next start",
    },
    Line {
        name: "gc",
        args: "[--delete [--unreferenced]]",
        blurb: "what the store holds, and what of it can go",
    },
    Line {
        name: "secret",
        args: "list|set NAME|remove NAME",
        blurb: "values `ask` keeps, shared by every box",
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

fn lines() -> impl Iterator<Item = &'static Line> {
    [START, BOXES, ROLES, REST].into_iter().flatten()
}

/// The first word of every command on the page: what the binary's
/// dispatch must answer to, no more and no less.
pub fn verbs() -> std::collections::BTreeSet<&'static str> {
    lines()
        .filter_map(|line| line.name.split(' ').next())
        .collect()
}

/// How `command` is typed, off the table the page is rendered from, so a
/// refusal and the page cannot disagree.
pub fn usage(command: &str) -> String {
    let spelled: Vec<String> = lines()
        .filter(|line| {
            line.name == command
                || line
                    .name
                    .strip_prefix(command)
                    .is_some_and(|rest| rest.starts_with(' '))
        })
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

/// The shape of a command line, for a refusal that had no more specific
/// one to give. Not the whole list: a wall of text under an error hides
/// the error, which is the thing the reader came for.
pub const USAGE: &str = "usage: wormhole <command> [args]";

/// The last line of every refusal. One place to go, named the same way
/// every time, so nobody has to guess what the tool is called next.
pub const MORE: &str = "run `wormhole help` for the whole tool on one page";

/// The masthead, and the two things every reader needs before the rest
/// means anything.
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
  The box is on the host's network and reaches what the host reaches.
  Its login is yours to pick: none (a clean home, /login in the box),
  copy (yours, copied in once), share (your file, bound read-write).

PANEL   (bare `wormhole`)
  Five tabs (`tab`): boxes, roles, store, secrets, host. `?` lists that
  tab's keys, `/` filters, `:` runs any command here. x and r ask, y is yes.
  Enter joins a running box, or asks an idle one which folder to start in.

MANIFEST
  ./wormhole.toml is the whole recipe; nothing reaches the box unless it
  names it. Only changing an [image] key makes the next start rebuild.

  version = 1

  [image]
  base = "https://.../rootfs.tar.gz"
  base_sha256 = "<64 hex>"          # checked before anything is extracted
  packages = ["git", "nodejs"]      # apk add, once, when the image is built
  build = ["npm i -g some-tool"]    # shell lines, in order, as root

  [[image.artifact]]                # a file fetched on the HOST and proved
  url = "https://.../tool.tgz"      # by its digest, then handed to the
  sha256 = "<64 hex>"               # build read-only. The box opens no
  into = "/tmp/tool.tgz"            # connection for it

  [agent]
  run = "claude"                    # or ["claude", "codex", "grok", "kilo"]
  model = "claude-opus-5"           # the way this agent reads a model
  instructions = "ROLE.md"          # added to the built-in instructions
  preflight = "hooks/setup.sh"      # runs in the box before the agent
  rules = "rules"                   # read on demand; ~/rules in the box
  resume = "anywhere"               # one box for every folder; default "here"

  [access]                          # baseline: this folder, no login
  credentials = "none"              # or "copy" / "share" — see above
  dns = "1.1.1.1"                   # absent: the host's own resolver
  host_ca = true                    # trust what the host trusts (TLS)
  grants = ["~/some/path"]          # more host paths, read-write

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
  hooks/setup.sh runs in the box before the agent, with WORMHOLE_RUN set
  to the product this box is. Set up that one. Install into $HOME:
  the box's cwd is your workspace, and a tool told nothing writes there.

  case "$WORMHOLE_RUN" in         # every tool has its own name for a CLI
    claude) skills_agent=claude-code ;;   # the `skills` installer's name
    codex | grok | kilo) skills_agent=$WORMHOLE_RUN ;;
  esac
  npx -y skills add owner/repo --skill '*' -a "$skills_agent" -g --yes
  "$WORMHOLE_RUN" mcp add context7 -- npx -y @upstash/context7-mcp
  [ "$WORMHOLE_RUN" = claude ] && claude plugin install name@marketplace

  Warn and go on when an extra fails. exit 1 only when the CLI itself is
  missing: a failing hook stops the box. No secrets here; use [env] ask.
  Skills, MCP and plugins stay in $HOME: install them once, behind a stamp.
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
  unproven (a recipe could not be read) and live are never taken.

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

/// The page. Prose in raw strings, so what is written is what prints;
/// command lists rendered from the one table above, so they cannot drift.
pub fn page() -> String {
    let mut out = String::from(HEAD);
    section(&mut out, START);
    out.push_str(WHAT_A_BOX_IS);
    section(&mut out, BOXES);
    out.push_str(AFTER_BOXES);
    section(&mut out, ROLES);
    out.push_str(HOOK);
    out.push_str(UPDATE);
    section(&mut out, REST);
    out.push_str(TAIL);
    out
}

/// One block of commands, with the blurbs lined up under each other.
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

    /// An agent reads this once and then acts on it, so what it costs to
    /// read matters as much as what it says. Wide enough for a terminal
    /// nobody has resized, short enough to keep.
    #[test]
    fn the_page_fits_a_terminal_and_a_context_window() {
        let page = page();
        let lines: Vec<&str> = page.lines().collect();
        assert!(lines.len() < 160, "{} lines is too long", lines.len());
        for line in &lines {
            assert!(
                line.chars().count() <= 80,
                "{} columns: {line:?}",
                line.chars().count()
            );
        }
    }

    /// Every command is spelled the way it is typed, so an agent can lift
    /// a line out of the page and run it.
    #[test]
    fn the_page_names_every_command_it_lists() {
        let page = page();
        for line in lines() {
            assert!(page.contains(line.name), "{} is not on the page", line.name);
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
    }

    #[test]
    fn a_command_nobody_listed_gets_the_general_shape() {
        assert_eq!(usage("frobnicate"), USAGE);
    }

    /// The things somebody comes to this page to find out. Named here so
    /// dropping one is a failing test rather than a quiet regression.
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
        ] {
            assert!(page.contains(topic), "the page never mentions {topic:?}");
        }
    }

    /// The page is prose in constants, so nothing renders the products
    /// into it. This keeps it from drifting from the registry.
    #[test]
    fn the_page_offers_every_product() {
        let page = page();
        let products: Vec<&str> = crate::manifest::products().collect();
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

    /// A wall of text under an error hides the error. One line of shape,
    /// one line saying where the rest is.
    #[test]
    fn a_refusal_points_at_the_page_instead_of_reprinting_it() {
        assert_eq!(USAGE.lines().count(), 1, "{USAGE}");
        assert_eq!(MORE.lines().count(), 1, "{MORE}");
        assert!(MORE.contains("wormhole help"), "{MORE}");
        // The prefix `usage()` keys off to tell a parser's answer from a
        // sentence. Pinned here, beside the string it is checked against.
        assert!(USAGE.starts_with("usage:"), "{USAGE}");
    }

    /// The blurbs line up, which is most of what makes a list scannable.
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
