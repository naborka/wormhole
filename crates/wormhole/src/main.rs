mod attach;
mod boundary;
mod confined;
mod image;
mod lifecycle;
mod lock;
mod panel;
mod probes;
mod ps;
mod records;
mod roles;
mod seccomp;
mod secrets;
mod seed;
mod start;
mod store;
mod terminfo;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::lifecycle::{
    Claimed, find_targets, remove_cmd, rename_cmd, reset_cmd, stop_box, stop_cmd,
};
use crate::records::{kept_boxes, live_boxes, report_problems};
use crate::secrets::{forget_secret, keep_secret, read_secrets, secret_cmd};
use crate::start::init_cmd;
use crate::store::{gc_cmd, store_items, sweep_store};
use wormhole_core::{doctor, gc, help, home, paths, product, recipe, tui};

const MANIFEST: &str = "wormhole.toml";

/// What `env` and `docker run` exit with when the tool failed, not the
/// command.
const TOOL_FAILED: i32 = 125;

/// The instructions every box hands its agent, whatever the role. Baked
/// into the binary so every workspace gets them without carrying a copy.
const DEFAULT_INSTRUCTIONS: &str = include_str!("../../../AGENT.md");

type Command = fn(&[String]) -> !;

/// Every command a person types. The help page lists exactly these.
const COMMANDS: &[(&str, Command)] = &[
    ("help", help_cmd),
    ("version", version_cmd),
    ("doctor", doctor_cmd),
    ("init", init_cmd),
    ("build", start::build),
    ("box", start::run_box),
    ("ps", ps::ps),
    ("attach", attach::attach),
    ("stop", stop_cmd),
    ("rename", rename_cmd),
    ("reset", reset_cmd),
    ("remove", remove_cmd),
    ("role", roles::role_cmd),
    ("gc", gc_cmd),
    ("secret", secret_cmd),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(name) = args.first().map(String::as_str) else {
        tui();
    };
    let rest = &args[1..];
    match name {
        "--help" | "-h" => help_cmd(rest),
        "--version" | "-V" => version_cmd(rest),
        // wormhole's own re-entries, not for anybody to type.
        "__boxed" => boundary::boxed_child(rest),
        "__probe" => probes::child_probe(),
        _ => match COMMANDS.iter().find(|(known, _)| *known == name) {
            Some((_, run)) => run(rest),
            None => usage("unknown command"),
        },
    }
}

/// Asked for, so it goes to stdout and exits 0.
fn help_cmd(_: &[String]) -> ! {
    print!("{}", help::page());
    std::process::exit(0);
}

fn version_cmd(_: &[String]) -> ! {
    println!("wormhole {}", wormhole_core::VERSION);
    std::process::exit(0);
}

fn doctor_cmd(_: &[String]) -> ! {
    let verdict = doctor::evaluate(probes::run_all());
    print!("{verdict}");
    std::process::exit(verdict.status.exit_code());
}

/// What the workspace's own manifest is called on any screen that says
/// which recipe it picked. One text, so `init`, the panel and a launch
/// cannot drift by a word — the tests assert on it.
pub const WORKSPACE_LABEL: &str = "wormhole.toml (this workspace)";

/// The starter recipe, kept as one file so the binary that writes it and
/// the handbook that prints it can never disagree about what a new
/// workspace gets.
const STARTER: &str = include_str!("../../../templates/wormhole.toml");

/// Replaces a file in one step: write beside it, then `rename(2)` over it.
/// The one body behind every file another process reads while we write it
/// — a registry entry, a compiled terminal description.
/// The partial is named by the writing process, so two writers never share
/// one.
pub(crate) fn replace_file(file: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    replace(file, content.as_ref(), None)
}

/// The same, for a file only its owner may read. A credential must never
/// sit world-readable, not even for the instant between writing it and
/// fixing its mode — so the mode is set on the partial, before the rename
/// that publishes it.
pub(crate) fn replace_file_private(file: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    replace(file, content.as_ref(), Some(0o600))
}

fn replace(file: &Path, content: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let partial = file.with_extension(format!("{}.partial", std::process::id()));
    std::fs::write(&partial, content)
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(mode))
            .map_err(|e| format!("cannot restrict {}: {e}", partial.display()))?;
    }
    std::fs::rename(&partial, file).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("cannot move into {}: {e}", file.display())
    })
}
/// Now as unix seconds; a clock before 1970 reads as zero rather than a
/// panic.
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What `reap` renames a dead box's directory to, so no scan mistakes it
/// for an entry.
const DEAD: &str = "dead";

/// The control surface: bare `wormhole`. Every box this host keeps, not
/// only the running ones. Enter joins a running box's agent or starts an
/// idle one again, `n` starts another box here, `d` stops, `q` quits.
fn tui() -> ! {
    // Held across the loop, so a trip through the role list or the
    // workspace picker comes back to the row it was opened from.
    let mut panel = tui::Tui::default();
    let mut machine = Machine {
        data_home: data_home(),
    };
    loop {
        let picked = panel::run(&mut panel, &mut machine).unwrap_or_else(|e| fail(&e));
        let data_home = machine.data_home.clone();
        match picked {
            panel::Pick::Quit => std::process::exit(0),
            panel::Pick::Attach(id) => session(&["attach".to_owned(), id], None),
            panel::Pick::Workspaces(id) => start_somewhere(&data_home, &id),
            panel::Pick::New => new_box_from_panel(&data_home),
        }
    }
}

/// Runs one of this tool's own commands on the terminal the panel gave
/// back, and returns when it ends, so the panel is drawn again: a
/// launcher that exits is a list you cannot come back to. As itself, in
/// a child, for the same reason the palette does. A session that failed
/// waits for a key first, or the panel would cover what it said.
fn session(argv: &[String], cwd: Option<&Path>) {
    let line = format!("wormhole {}", argv.join(" "));
    let me = match std::env::current_exe() {
        Ok(me) => me,
        Err(e) => return panel::pause(&format!("cannot find this wormhole to run: {e}")),
    };
    let mut command = std::process::Command::new(me);
    command.args(argv);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let waited = command.spawn().and_then(|mut child| {
        // Ctrl-C is the session's. A panel that died to it would hand the
        // shell the prompt while the box still owned the terminal.
        let _quiet = boundary::ignore_terminal_signals();
        child.wait()
    });
    match waited {
        Ok(status) if status.success() => {}
        Ok(status) => panel::pause(&format!("{line}: {status}")),
        Err(e) => panel::pause(&format!("cannot run {line}: {e}")),
    }
}
/// Every kept box with the pid running it, most recently used first —
/// which is resume order, so the list reads top-down as the boxes a bare
/// `wormhole box` would pick — and everything the scan could not read.
fn box_listings(data_home: &Path) -> Result<home::Scan, String> {
    let (live, mut problems) = live_boxes(data_home)?;
    let kept = kept_boxes(data_home)?;
    problems.extend(kept.problems);
    Ok(home::Scan {
        boxes: home::scan(kept.records, &live),
        problems,
    })
}

/// What the panel asks this host for. Every method is I/O — reading the
/// store, walking the data home, probing the kernel — which is why the
/// panel takes it as an interface rather than doing any of it.
struct Machine {
    data_home: PathBuf,
}

impl panel::Host for Machine {
    /// A store the panel cannot read is a line on its own screen, not a
    /// refusal: there is no way out of there that would not leave the
    /// terminal in raw mode, and an empty list that says why is honest.
    fn boxes(&mut self) -> home::Scan {
        box_listings(&self.data_home).unwrap_or_else(|e| home::Scan {
            boxes: Vec::new(),
            problems: vec![e],
        })
    }

    fn gather(&mut self, tab: tui::Tab, widened: bool) -> tui::Sheet {
        match tab {
            // The box list has its own body; this is asked for the rest.
            tui::Tab::Boxes => tui::Sheet::default(),
            tui::Tab::Roles => tui::roles_sheet(
                &roles::listed(&self.data_home),
                &paths::roles_dir(&config_home()).display().to_string(),
            ),
            tui::Tab::Store => {
                let sweep = gc::Sweep {
                    delete: false,
                    unreferenced: widened,
                };
                tui::store_sheet(&store_items(&self.data_home), sweep)
            }
            tui::Tab::Secrets => {
                tui::secrets_sheet(&read_secrets().keys().cloned().collect::<Vec<_>>())
            }
            tui::Tab::Doctor => tui::doctor_sheet(&doctor::evaluate(probes::run_all())),
        }
    }

    /// The same bodies the commands use, so what a key does in here and
    /// what the command does out there can never mean two things.
    fn act(&mut self, what: &tui::Act) -> Result<(), String> {
        let data_home = &self.data_home;
        let id = match what {
            tui::Act::Stop(pid) => return stop_box(data_home, *pid),
            tui::Act::Uninstall(name) => return roles::uninstall(name),
            tui::Act::Keep(name, value) => return keep_secret(name, value),
            tui::Act::Forget(name) => return forget_secret(name),
            tui::Act::Sweep(widened) => return sweep_store(data_home, *widened),
            tui::Act::Remove(id) | tui::Act::Reset(id) | tui::Act::Rename(id, _) => id,
        };
        // The panel always hands an id, and an id names its box from
        // anywhere, so the workspace decides nothing here.
        let (found, kept, _) = find_targets(data_home, Path::new(""), std::slice::from_ref(id))?;
        let target = found.first().ok_or_else(|| home::no_box_found(id))?;
        let claimed = Claimed::take(data_home, target)?;
        match what {
            tui::Act::Remove(_) => claimed.remove(data_home),
            tui::Act::Reset(_) => claimed.reset(data_home),
            tui::Act::Rename(_, name) => claimed.rename(data_home, &kept, name),
            _ => unreachable!("returned above"),
        }
    }

    fn recipe(&mut self, name: &str) -> Result<String, String> {
        roles::recipe_of(name)
    }

    fn install(&mut self, reference: &str) -> Result<(), String> {
        roles::install(reference)
    }

    /// Runs one of this tool's own commands and hands back what it
    /// printed.
    ///
    /// As itself, in a child: the palette shows the command line, so
    /// running anything other than that line would make the line a lie —
    /// and every one of these commands already ends in `exit`, which is
    /// not something a panel can do in the middle of its own loop.
    fn run(&mut self, argv: &[String]) -> Result<String, String> {
        let me = std::env::current_exe()
            .map_err(|e| format!("cannot find this wormhole to run: {e}"))?;
        let done = std::process::Command::new(me)
            .args(argv)
            .output()
            .map_err(|e| format!("cannot run wormhole {}: {e}", argv.join(" ")))?;
        Ok(format!(
            "{}{}",
            String::from_utf8_lossy(&done.stdout),
            String::from_utf8_lossy(&done.stderr)
        ))
    }
}

/// The record behind a row the panel handed back, or nothing when the box
/// has gone since it was drawn.
fn panel_record(data_home: &Path, id: &str) -> Option<home::Record> {
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&kept.problems);
    kept.records.into_iter().find(|record| record.id == id)
}

/// Starting a box is starting it somewhere, so the start stands in that
/// directory rather than passing it along: `wormhole box` takes no
/// workspace argument, and the workspace is where you are.
fn start_in(id: &str, workspace: &Path) {
    // No `--role`: a named box starts from the role it records.
    session(
        &["box".to_owned(), "--id".to_owned(), id.to_owned()],
        Some(workspace),
    );
}

/// `w` in the panel: which workspace to start this box in.
///
/// The gap this closes: a box's record has always carried every workspace
/// it served, `ps` said `+N` about them, and nothing could name one. The
/// answer was to quit, `cd` there and retype the id.
///
/// Returns to the panel on any refusal or back-out, because one box that
/// cannot be started somewhere is no reason to lose the list.
fn start_somewhere(data_home: &Path, id: &str) {
    let Some(record) = panel_record(data_home, id) else {
        return;
    };
    let here = here();
    let choices = home::resume_choices(&record, &here, &|path: &Path| path.is_dir());
    // Nothing to offer means every workspace it served is gone, which is
    // what `resume_in` already has a sentence for.
    if choices.list.is_empty() {
        say(&home::resume_in(&record, &here, Path::is_dir)
            .err()
            .unwrap_or_else(|| format!("box {id} has nowhere to start")));
        return;
    }
    let items: Vec<String> = choices.list.iter().map(home::Choice::line).collect();
    let Some(at) =
        panel::choose_at(tui::WHERE_HEADING, &items, choices.at).unwrap_or_else(|e| fail(&e))
    else {
        return;
    };
    let chosen = &choices.list[at];
    // A tree it has never served is not a place it goes back to, it is a
    // place it is being given. What that costs is read first, in full,
    // like any other start that hands a box something it did not have.
    if chosen.fresh && !widening(data_home, &record, &chosen.path) {
        return;
    }
    start_in(id, &chosen.path.clone());
}

/// Shows what starting this box in a tree it has never served would mean,
/// with the recipe under it, and whether the answer was yes.
fn widening(data_home: &Path, record: &home::Record, here: &Path) -> bool {
    let role = record.role_ref();
    let resolved = match roles::try_resolve_manifest(role.as_deref()) {
        Ok(resolved) => resolved,
        Err(why) => {
            say(&why);
            return false;
        }
    };
    // A role edited to drop the product this box records still lists and
    // still has a home, so this is reachable — and it is a sentence on a
    // screen, never the end of the panel. One unstartable box must not
    // take the list of every other one with it.
    let shown = match product::bound(resolved.manifest, record.agent.as_deref()) {
        Ok(shown) => shown,
        Err(why) => {
            say(&why.to_string());
            return false;
        }
    };
    let image = paths::image_dir(data_home, &recipe::digest(&shown.image));
    let text = tui::widening(&record.id, here)
        + "\n"
        + &tui::preview(
            &shown,
            role.as_deref().unwrap_or(WORKSPACE_LABEL),
            image.is_dir(),
        );
    panel::confirm(&text).unwrap_or_else(|e| fail(&e))
}

/// One sentence on a screen of its own, for a refusal the panel has to
/// hand back rather than print: it owns the terminal, and anything
/// written to it draws over the box list.
fn say(what: &str) {
    panel::message(what).unwrap_or_else(|e| fail(&e));
}

/// `n` in the panel: pick what the new box starts from — the workspace's
/// own manifest or an installed role — see everything it will share, then
/// start it. Backing out at any screen returns to the panel.
fn new_box_from_panel(data_home: &Path) {
    let workspace_manifest = PathBuf::from(MANIFEST).is_file();
    let roles = roles::installed_roles();
    if !workspace_manifest && roles.is_empty() {
        fail(&format!(
            "no {MANIFEST} in this workspace and no roles in {}",
            paths::roles_dir(&config_home()).display()
        ));
    }
    let mut sources: Vec<Option<String>> = Vec::new();
    if workspace_manifest {
        sources.push(None);
    }
    sources.extend(roles.into_iter().map(|role| Some(role.name)));
    let label = |source: &Option<String>| match source {
        None => WORKSPACE_LABEL.to_owned(),
        Some(role) => format!("role {role}"),
    };
    let labels: Vec<String> = sources.iter().map(label).collect();
    loop {
        let Some(index) = panel::choose(&labels).unwrap_or_else(|e| fail(&e)) else {
            return;
        };
        let role = sources[index].as_deref();
        // A role the panel can list is not a role it can always start —
        // one pinned to a commit this host has not fetched is listed,
        // startable by name, and needs `wormhole role add` first. Shown on
        // a screen and returned from, because taking the whole panel down
        // over one unready row would lose every other one with it.
        let resolved = match roles::try_resolve_manifest(role) {
            Ok(resolved) => resolved,
            Err(why) => {
                say(&format!("{}\n\n{why}\n", labels[index]));
                continue;
            }
        };
        // Several products: pick one. One product: nothing to choose.
        // Backing out returns to the role list, not the box list.
        let run = if let Some(names) = wormhole_core::tui::pick_run(&resolved.manifest) {
            let names = names.to_vec();
            match panel::choose_from(tui::RUN_HEADING, &names).unwrap_or_else(|e| fail(&e)) {
                Some(i) => Some(names[i].clone()),
                None => continue,
            }
        } else {
            None
        };
        let shown = product::bound(resolved.manifest, run.as_deref())
            .unwrap_or_else(|e| fail(&e.to_string()));
        let digest = recipe::digest(&shown.image);
        let image = paths::image_dir(data_home, &digest);
        // Everything a start can be told, before the screen that shows
        // what the box will see. `--new`, because the key is `n` for new:
        // an idle box is resumed with Enter on its own row, where you can
        // see which one you are getting.
        let form = tui::Form::new(role, run.as_deref());
        let Some(args) = panel::fill(form).unwrap_or_else(|e| fail(&e)) else {
            continue;
        };
        let text = wormhole_core::tui::preview(&shown, &labels[index], image.is_dir());
        if panel::confirm(&text).unwrap_or_else(|e| fail(&e)) {
            let mut argv = vec!["box".to_owned()];
            argv.extend(args);
            return session(&argv, None);
        }
    }
}

/// The workspace a command was typed in. A box belongs to one tree, and
/// this is what says which tree the person asking is standing in.
fn here() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|e| fail(&format!("cannot read the working directory: {e}")))
}

fn host_env() -> BTreeMap<String, String> {
    std::env::vars().collect()
}

fn config_home() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

fn data_home() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

fn xdg_dir(var: &str, home_suffix: &str) -> PathBuf {
    let wanted = std::env::var_os(var).map(PathBuf::from);
    match std::env::var_os("HOME") {
        Some(home) => paths::xdg_dir(wanted.as_deref(), Path::new(&home), home_suffix),
        // Nothing to fall back to, so the variable must carry the whole
        // answer itself.
        None => wanted
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| fail(&format!("neither {var} nor HOME names an absolute path"))),
    }
}

fn fail(error: &str) -> ! {
    eprintln!("wormhole: {error}");
    std::process::exit(1);
}

fn usage(error: &str) -> ! {
    // The parsers already answer with a usage line for the exact command,
    // which beats a general one. Anything else is a sentence, and gets the
    // tool's name in front of it and the general shape under it.
    if error.starts_with("usage:") {
        eprintln!("{error}");
    } else {
        eprintln!("wormhole: {error}");
        eprintln!("{}", help::USAGE);
    }
    eprintln!("{}", help::MORE);
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use super::COMMANDS;

    #[test]
    fn the_help_page_lists_exactly_the_commands_the_dispatch_answers() {
        let dispatched: std::collections::BTreeSet<&str> =
            COMMANDS.iter().map(|(name, _)| *name).collect();
        assert_eq!(dispatched, wormhole_core::help::verbs());
        assert_eq!(
            dispatched.len(),
            COMMANDS.len(),
            "a command is listed twice"
        );
    }

    #[test]
    fn every_command_the_dispatch_answers_is_in_the_palette() {
        use wormhole_core::home;
        use wormhole_core::tui::{Press, Tui, Viewport};

        let record = |id: &str| {
            let toml =
                format!("id = \"{id}\"\nworkspace = \"/w\"\ncreated_unix = 1\nstarted_unix = 2\n");
            home::parse(&toml, &format!("w-{id}")).expect("a record")
        };
        // One running and one idle: a verb that applies to one state is
        // offered in that state, so what the palette reaches is the union
        // of both — and offering `stop` on an idle box would be offering
        // a key that does nothing.
        let mut panel = Tui::default();
        panel.refresh(home::Scan {
            boxes: vec![
                home::Listing {
                    record: record("a3f9c1e40b2d"),
                    running: Some(8213),
                },
                home::Listing {
                    record: record("7d2e04ab91ff"),
                    running: None,
                },
            ],
            problems: Vec::new(),
        });
        let mut offered = String::new();
        for _ in 0..2 {
            for entry in panel.commands() {
                offered.push_str(&entry.command);
                offered.push('\n');
            }
            panel.update(Press::Typed('j'), Viewport::FALLBACK);
        }

        for (name, _) in COMMANDS {
            assert!(
                offered.contains(&format!("wormhole {name}")),
                "`wormhole {name}` is dispatched and is in no palette entry:\n{offered}"
            );
        }
    }
}
