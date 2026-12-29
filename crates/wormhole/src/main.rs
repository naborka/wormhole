mod attach;
mod boundary;
mod confined;
mod disk;
mod image;
mod lifecycle;
mod lock;
mod network;
mod panel;
mod probes;
mod ps;
mod records;
mod roles;
mod seccomp;
mod secrets;
mod seed;
mod ssh_agent;
mod start;
mod store;
mod terminfo;
mod tree;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::lifecycle::{
    Claimed, GRACE, find_targets, remove_cmd, rename_cmd, reset_cmd, stop_box, stop_cmd,
};
use crate::records::{kept_boxes, live_boxes, report_problems};
use crate::secrets::{forget_secret, keep_secret, secret_cmd, try_read_secrets};
use crate::start::init_cmd;
use crate::store::{gc_cmd, store_items, sweep_store};
use wormhole_core::{doctor, gc, help, home, paths, product, recipe, run, ssh, tui};

const MANIFEST: &str = "wormhole.toml";

/// What `env` and `docker run` exit with when the tool failed, not the
/// command.
const TOOL_FAILED: i32 = 125;

/// The instructions every box hands its agent, whatever the role.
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
    ("ssh", ssh_agent::ssh_cmd),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(name) = args.first().map(String::as_str) else {
        tui();
    };
    let rest = &args[1..];
    // `--help` before any `--` is the command's own help; after `--` it
    // is an argument of the command run inside the box.
    if !name.starts_with("__")
        && rest
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| arg == "--help" || arg == "-h")
    {
        help_cmd(&[name.to_owned()]);
    }
    match name {
        "--help" | "-h" => help_cmd(rest),
        "--version" | "-V" => version_cmd(rest),
        // wormhole's own re-entries, not for anybody to type.
        "__boxed" => boundary::boxed_child(rest),
        "__probe" => probes::child_probe(rest),
        _ => match COMMANDS.iter().find(|(known, _)| *known == name) {
            Some((_, run)) => run(rest),
            None => usage("unknown command"),
        },
    }
}

/// Asked for, so it goes to stdout and exits 0.
fn help_cmd(args: &[String]) -> ! {
    match args {
        [] => print!("{}", help::page()),
        [name] => match help::command_page(name) {
            Some(page) => print!("{page}"),
            None => usage(&format!("no help for {name}")),
        },
        _ => usage(&help::usage("help")),
    }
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

/// What the workspace's own manifest is called on every screen.
pub const WORKSPACE_LABEL: &str = "wormhole.toml (this workspace)";

/// What `init` writes. The handbook prints the same file.
const STARTER: &str = include_str!("../../../templates/wormhole.toml");

/// Replaces a file in one step, for a file another process reads while
/// it is written: a partial beside it, named by the writing process, then
/// `rename(2)` over it.
pub(crate) fn replace_file(file: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    replace(file, content.as_ref(), None)
}

/// The same, for a file only its owner may read. The partial is made
/// with that mode: a credential is never wider, not even for an instant.
pub(crate) fn replace_file_private(file: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    replace(file, content.as_ref(), Some(0o600))
}

fn replace(file: &Path, content: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let partial = file.with_extension(format!("{}.partial", std::process::id()));
    let _ = std::fs::remove_file(&partial);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode.unwrap_or(0o644))
        .open(&partial)
        .and_then(|mut made| made.write_all(content))
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    std::fs::rename(&partial, file).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("cannot move into {}: {e}", file.display())
    })
}

/// A clock before 1970 reads as zero.
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What `reap` renames a dead box's directory to, so no scan mistakes it
/// for an entry.
const DEAD: &str = "dead";

/// The panel: bare `wormhole`. Leaves it to run what was picked on the
/// terminal it gave back, and draws it again when that ends.
fn tui() -> ! {
    // Held across the loop, so a trip through the role list or the
    // workspace picker comes back to the row it was opened from.
    let mut panel = tui::Panel::default();
    let mut machine = Machine {
        data_home: data_home(),
    };
    loop {
        let picked = panel::run(&mut panel, &mut machine).unwrap_or_else(|e| fail(&e));
        let data_home = machine.data_home.clone();
        match picked {
            panel::Pick::Quit => std::process::exit(0),
            panel::Pick::Attach(id) => {
                session(&["attach".to_owned(), id], None);
            }
            panel::Pick::Workspaces(id) => start_somewhere(&data_home, &id),
            panel::Pick::New => new_box_from_panel(&data_home),
            // What it printed is the point of running it: read first.
            panel::Pick::Run(argv) => {
                if session(&argv, None) {
                    panel::pause(&format!("wormhole {} done", argv.join(" ")));
                }
            }
        }
    }
}

/// Runs one of this tool's own commands on the terminal the panel gave
/// back, and returns when it ends, so the panel is drawn again: a
/// launcher that exits is a list you cannot come back to. As itself, in
/// a child: every command ends in `exit`, which the panel's loop cannot.
/// A session that failed waits for a key first, or the panel would cover
/// what it said. Whether it succeeded.
fn session(argv: &[String], cwd: Option<&Path>) -> bool {
    let line = format!("wormhole {}", argv.join(" "));
    let me = match std::env::current_exe() {
        Ok(me) => me,
        Err(e) => {
            panel::pause(&format!("cannot find this wormhole to run: {e}"));
            return false;
        }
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
        Ok(status) if status.success() => return true,
        Ok(status) => panel::pause(&format!("{line}: {status}")),
        Err(e) => panel::pause(&format!("cannot run {line}: {e}")),
    }
    false
}

/// Every kept box with the pid running it, most recently used first,
/// which is resume order: the list reads top-down as the boxes a bare
/// `wormhole box` would pick. And everything the scan could not read.
fn box_listings(data_home: &Path) -> Result<home::Scan, String> {
    let (live, mut problems) = live_boxes(data_home)?;
    let kept = kept_boxes(data_home)?;
    problems.extend(kept.problems);
    Ok(home::Scan {
        boxes: home::scan(kept.records, &live),
        problems,
    })
}

/// What the panel asks this host for. Every method is I/O: reading the
/// store, walking the data home, probing the kernel.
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
            tui::Tab::Secrets => match try_read_secrets() {
                Ok(store) => tui::secrets_sheet(&store.keys().cloned().collect::<Vec<_>>()),
                Err(why) => tui::Sheet {
                    empty: why,
                    ..tui::Sheet::default()
                },
            },
            tui::Tab::Ssh => match ssh_agent::discover_hosts() {
                Ok(hosts) => tui::ssh_sheet(&ssh_agent::to_tui_rows(&hosts)),
                Err(why) => tui::Sheet {
                    empty: why,
                    ..tui::Sheet::default()
                },
            },
            tui::Tab::Doctor => tui::doctor_sheet(&doctor::evaluate(probes::run_all())),
        }
    }

    /// The same bodies the commands use, so what a key does in here and
    /// what the command does out there can never mean two things.
    fn act(&mut self, what: &tui::Act) -> Result<(), String> {
        let data_home = &self.data_home;
        let id = match what {
            tui::Act::Stop(pid) => return stop_box(data_home, *pid, GRACE),
            tui::Act::Uninstall(name) => return roles::uninstall(name),
            tui::Act::Keep(name, value) => return keep_secret(name, value),
            tui::Act::Forget(name) => return forget_secret(name),
            tui::Act::Sweep(widened) => return sweep_store(data_home, *widened),
            tui::Act::ToggleSshDefault(alias) => {
                return ssh_agent::toggle_default(alias).map(|_| ());
            }
            tui::Act::RemoveSsh(alias) => return ssh_agent::remove_custom(alias),
            tui::Act::SetBoxSsh(id, hosts) => {
                return ssh_agent::set_box_ssh(data_home, id, hosts.clone());
            }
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

    fn add_ssh(&mut self, spec: &str) -> Result<(), String> {
        ssh_agent::add_custom(spec).map(|_| ())
    }

    fn scan_ssh(&mut self, alias: &str) -> Result<(String, String), String> {
        ssh_agent::scan_for_panel(alias)
    }

    fn save_ssh_trust(&mut self, raw_lines: &str) -> Result<(), String> {
        ssh_agent::append_known_hosts(raw_lines).map(|_| ())
    }

    fn box_ssh_items(&mut self, id: &str) -> Result<Vec<tui::CheckItem>, String> {
        ssh_agent::box_ssh_checklist(&self.data_home, id)
    }

    fn untrusted_ssh(&mut self, aliases: &[String]) -> Vec<String> {
        ssh_agent::untrusted_aliases(aliases)
    }

    fn gather_async(
        &mut self,
        tab: tui::Tab,
        widened: bool,
    ) -> Option<std::sync::mpsc::Receiver<tui::Sheet>> {
        // Walking the store, discovering SSH hosts and probing the host
        // can each wait on the disk, child processes or systemd. The
        // small tabs read a few files and stay on this thread.
        if !matches!(tab, tui::Tab::Store | tui::Tab::Ssh | tui::Tab::Doctor) {
            return None;
        }
        let data_home = self.data_home.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut machine = Machine { data_home };
            let _ = sender.send(panel::Host::gather(&mut machine, tab, widened));
        });
        Some(receiver)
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

/// Enter on an idle box: asks which workspace to start it in, and starts
/// it there. Returns to the panel on any refusal or back-out: one box
/// that cannot be started somewhere is no reason to lose the list.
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
    let places = tui::Picker::new(tui::WHERE_HEADING, items).starting_at(choices.at);
    let Some(at) = panel::show(places).unwrap_or_else(|e| fail(&e)) else {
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
    let roles::Resolved {
        manifest,
        approval,
        files,
        ..
    } = match roles::try_resolve_manifest(role.as_deref()) {
        Ok(resolved) => resolved,
        Err(why) => {
            say(&why);
            return false;
        }
    };
    // Reachable: a role edited to drop the product this box records
    // still lists and still has a home. One unstartable box must not take
    // the list of every other one with it.
    let shown = match product::bound(manifest, record.agent.as_deref()) {
        Ok(shown) => shown,
        Err(why) => {
            say(&why.to_string());
            return false;
        }
    };
    let image = paths::image_dir(data_home, &recipe::digest(&shown.image));
    let store = ssh_agent::try_read_store().unwrap_or_else(|e| fail(&e));
    let manifest_ssh = shown.access.ssh.as_ref();
    let manifest_hosts = manifest_ssh.map_or(&[][..], |ssh| ssh.hosts.as_slice());
    let ssh_hosts =
        ssh::effective_hosts(record.ssh_hosts.as_deref(), &store.defaults, manifest_hosts);
    let text = tui::widening(&record.id, here)
        + "\n"
        + &roles::preview_text(&roles::PreviewInput {
            manifest: &shown,
            files: &files,
            label: role.as_deref().unwrap_or(WORKSPACE_LABEL),
            image_ready: image.is_dir(),
            credentials: shown.access.credentials,
            ssh_hosts: &ssh_hosts,
            ssh_key: manifest_ssh.and_then(|ssh| ssh.key.as_deref()),
            env_extra: &[],
            command: None,
        });
    if !panel::confirm(&text).unwrap_or_else(|e| fail(&e)) {
        return false;
    }
    match approval.record(data_home) {
        Ok(()) => true,
        Err(why) => {
            say(&why);
            false
        }
    }
}

/// One sentence on a screen of its own, for a refusal the panel has to
/// hand back rather than print: it owns the terminal, and anything
/// written to it draws over the box list.
fn say(what: &str) {
    panel::show(tui::Reader::message(what)).unwrap_or_else(|e| fail(&e));
}

/// `n` in the panel: pick what the new box starts from, the workspace's
/// own manifest or an installed role, see everything it will share, then
/// start it. Backing out at any screen returns to the panel.
fn new_box_from_panel(data_home: &Path) {
    let workspace_manifest = PathBuf::from(MANIFEST).is_file();
    let roles = roles::installed_roles();
    if !workspace_manifest && roles.is_empty() {
        return say(&format!(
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
        let recipes = tui::Picker::new(tui::NEW_HEADING, labels.clone());
        let Some(index) = panel::show(recipes).unwrap_or_else(|e| fail(&e)) else {
            return;
        };
        let role = sources[index].as_deref();
        // A role the panel can list is not a role it can always start:
        // one pinned to a commit this host has not fetched needs
        // `wormhole role add` first. Said on a screen and returned from.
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
        // Everything a start can be told, before the screen that shows
        // what the box will see. `--new`, because the key is `n` for new:
        // an idle box is resumed with Enter on its own row, where you can
        // see which one you are getting.
        let form = tui::Form::new(role, run.as_deref());
        let Some(args) = panel::show(form).unwrap_or_else(|e| fail(&e)) else {
            continue;
        };
        // The form may have changed the recipe, product, login, variables
        // or command. The preview must come from the arguments that will
        // actually run, never from the pick before the form.
        let parsed = match run::parse_box_args(&args) {
            Ok(parsed) => parsed,
            Err(why) => {
                say(&format!("{why}\n"));
                continue;
            }
        };
        let roles::Resolved {
            manifest,
            approval,
            files,
            ..
        } = match roles::try_resolve_manifest(parsed.role.as_deref()) {
            Ok(resolved) => resolved,
            Err(why) => {
                say(&format!("{why}\n"));
                continue;
            }
        };
        if parsed.run.is_none()
            && let Some(names) = tui::pick_run(&manifest)
        {
            say(&format!("{}\n", product::need_run(names)));
            continue;
        }
        let product = match product::bind(&manifest, parsed.run.as_deref()) {
            Ok(product) => product,
            Err(why) => {
                say(&format!("{why}\n"));
                continue;
            }
        };
        let credentials = parsed.credentials.unwrap_or(manifest.access.credentials);
        if let Some(product) = product
            && let Some(refusal) = product.credentials_refusal(credentials)
        {
            say(&format!("{refusal}\n"));
            continue;
        }
        let shown = match product::bound(manifest, parsed.run.as_deref()) {
            Ok(shown) => shown,
            Err(why) => {
                say(&format!("{why}\n"));
                continue;
            }
        };
        let image = paths::image_dir(data_home, &recipe::digest(&shown.image));
        let store = ssh_agent::try_read_store().unwrap_or_else(|e| fail(&e));
        let manifest_ssh = shown.access.ssh.as_ref();
        let manifest_hosts = manifest_ssh.map_or(&[][..], |ssh| ssh.hosts.as_slice());
        let ssh_hosts = ssh::effective_hosts(None, &store.defaults, manifest_hosts);
        let env_extra: Vec<String> = parsed.env.iter().map(|arg| arg.name.clone()).collect();
        let text = roles::preview_text(&roles::PreviewInput {
            manifest: &shown,
            files: &files,
            label: approval.label(),
            image_ready: image.is_dir(),
            credentials,
            ssh_hosts: &ssh_hosts,
            ssh_key: manifest_ssh.and_then(|ssh| ssh.key.as_deref()),
            env_extra: &env_extra,
            command: parsed.command.as_deref(),
        });
        if panel::confirm(&text).unwrap_or_else(|e| fail(&e)) {
            // The preview just agreed to is the approval: the start it
            // leads to must not ask again.
            if let Err(why) = approval.record(data_home) {
                say(&why);
                continue;
            }
            let mut argv = vec!["box".to_owned()];
            argv.extend(args);
            session(&argv, None);
            return;
        }
    }
}

/// The workspace a command was typed in.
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

/// Resolved: images and homes are bound from here, and a bind refuses a
/// source with a link in its path.
fn data_home() -> PathBuf {
    let dir = xdg_dir("XDG_DATA_HOME", ".local/share");
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::canonicalize(&dir))
        .unwrap_or_else(|e| fail(&format!("cannot open {}: {e}", dir.display())))
}

fn xdg_dir(var: &str, home_suffix: &str) -> PathBuf {
    let wanted = std::env::var_os(var).map(PathBuf::from);
    match std::env::var_os("HOME") {
        Some(home) => paths::xdg_dir(wanted.as_deref(), Path::new(&home), home_suffix),
        // Nothing to fall back to: the variable must be the whole answer.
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
    // A parser's own usage line for the exact command beats the general one.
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
        use wormhole_core::tui::{Panel, Press, Seen};

        let record = |id: &str| {
            let toml =
                format!("id = \"{id}\"\nworkspace = \"/w\"\ncreated_unix = 1\nstarted_unix = 2\n");
            home::parse(&toml, &format!("w-{id}")).expect("a record")
        };
        // One running and one idle: a verb that applies to one state is
        // offered in that state, so what the palette reaches is the union
        // of both — and offering `stop` on an idle box would be offering
        // a key that does nothing.
        let mut panel = Panel::default();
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
            panel.update(Press::Typed('j'), Seen::default());
        }

        for (name, _) in COMMANDS {
            assert!(
                offered.contains(&format!("wormhole {name}")),
                "`wormhole {name}` is dispatched and is in no palette entry:\n{offered}"
            );
        }
    }
}
