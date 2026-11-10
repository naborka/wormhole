//! Roles: installing one, listing them, and resolving the manifest a
//! start uses: the workspace's own, or a role reached by name, by
//! directory, or by pinned commit.

use std::path::{Path, PathBuf};

use wormhole_core::{manifest, paths, recipe, source};

use crate::{MANIFEST, config_home, data_home, fail, image, panel, replace_file, usage};

pub(crate) fn role_cmd(args: &[String]) -> ! {
    let done = match args {
        [verb, reference] if verb == "add" => add(reference, None),
        [verb, reference, flag, name] if verb == "add" && flag == "--as" => {
            add(reference, Some(name))
        }
        [verb] if verb == "list" => {
            list();
            Ok(())
        }
        [verb, name] if verb == "show" => recipe_of(name).map(|recipe| print!("{recipe}")),
        [verb, name] if verb == "remove" => {
            uninstall(name).map(|()| println!("role {name} removed"))
        }
        _ => usage(&wormhole_core::help::usage("role")),
    };
    match done {
        Ok(()) => std::process::exit(0),
        Err(e) => fail(&e),
    }
}

/// Only two kinds of source, unlike `--role`: an installed name is what
/// `add` produces, never what it takes, so a bare word here is a
/// directory.
fn add(reference: &str, name: Option<&str>) -> Result<(), String> {
    let name = match source::names(reference) {
        source::Names::Repo(_) => add_pinned(reference, name)?,
        source::Names::Dir(_) | source::Names::Installed(_) => {
            let (name, dir) = link(Path::new(reference), name)?;
            let line = format!("role {name} at {}", dir.display());
            print!("{}", preview_of(&dir, &line)?);
            name
        }
    };
    println!("role {name} installed; start it with `wormhole box --role {name}`");
    Ok(())
}

fn usable(name: String) -> Result<String, String> {
    if source::is_usable_name(&name) {
        Ok(name)
    } else {
        Err(source::SourceError::UnusableName(name).to_string())
    }
}

/// Gives a role you wrote a name, and returns the name and the directory.
///
/// A symlink, not a copy: the directory is the role, and a copy would
/// keep running what the recipe said on the day it was installed. Nothing
/// is approved: a directory can change a second after any approval.
fn link(path: &Path, name: Option<&str>) -> Result<(String, PathBuf), String> {
    let dir =
        std::fs::canonicalize(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !dir.join(MANIFEST).is_file() {
        return Err(format!(
            "{} has no {MANIFEST} in it, so it is not a role",
            path.display()
        ));
    }
    let name = usable(match name {
        Some(name) => name.to_owned(),
        None => dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned(),
    })?;
    let slot = paths::role_dir(&config_home(), &name);
    // Asked of the link itself, never through it.
    if std::fs::symlink_metadata(&slot).is_ok() {
        return Err(format!(
            "role {name} is already installed at {}; \
             `wormhole role remove {name}` frees the name",
            slot.display()
        ));
    }
    let roles = paths::roles_dir(&config_home());
    std::fs::create_dir_all(&roles)
        .map_err(|e| format!("cannot create {}: {e}", roles.display()))?;
    std::os::unix::fs::symlink(&dir, &slot)
        .map_err(|e| format!("cannot install role {name}: {e}"))?;
    Ok((name, dir))
}

/// Installs a role the panel was given the directory of. A role pinned to
/// somebody else's commit stays a typed `role add`: that approval is what
/// stands between a stranger's shell and this machine.
pub(crate) fn install(reference: &str) -> Result<(), String> {
    if let source::Names::Repo(_) = source::names(reference) {
        return Err(format!(
            "{reference} is a repository; `wormhole role add {reference}` fetches it, \
             shows the whole recipe and asks, which is not something a keystroke should do"
        ));
    }
    link(Path::new(reference), None).map(|_| ())
}

fn kind_of(dir: &Path) -> source::RoleKind {
    source::role_kind(
        dir.join(MANIFEST).is_file(),
        dir.join(source::POINTER).is_file(),
    )
}

fn read_pointer(dir: &Path) -> Result<source::Source, String> {
    let pointer = dir.join(source::POINTER);
    let text = std::fs::read_to_string(&pointer)
        .map_err(|e| format!("cannot read {}: {e}", pointer.display()))?;
    source::parse(&text).map_err(|e| e.to_string())
}

/// What a pin still needs before a box can start from it.
fn pin_state(data_home: &Path, sha: &str) -> source::Missing {
    source::missing(
        paths::checkout_dir(data_home, sha).is_dir(),
        paths::approval_file(data_home, sha).is_file(),
    )
}

/// One role under the config home, as the scan of that directory found
/// it.
pub(crate) struct Installed {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    /// A pointer at a commit, rather than a recipe on this machine.
    pub(crate) pinned: bool,
}

fn list() {
    let roles = listed(&data_home());
    if roles.is_empty() {
        println!(
            "no roles installed in {}",
            paths::roles_dir(&config_home()).display()
        );
        return;
    }
    let mut rows = vec![["NAME", "FROM", "STATE"].map(str::to_owned).to_vec()];
    rows.extend(
        roles
            .into_iter()
            .map(|role| vec![role.name, role.from, role.state]),
    );
    print!("{}", wormhole_core::table::render(&rows));
}

/// Every installed role, read off the disk. One body, so `role list` and
/// the roles tab cannot disagree.
pub(crate) fn listed(data_home: &Path) -> Vec<wormhole_core::tui::RoleRow> {
    installed_roles()
        .into_iter()
        .map(|role| {
            let (from, state) = if role.pinned {
                match read_pointer(&role.dir) {
                    Ok(pinned) => (
                        source::describe(&pinned),
                        pin_state(data_home, &pinned.sha).state().to_owned(),
                    ),
                    Err(_) => ("?".to_owned(), "unreadable pointer".to_owned()),
                }
            } else {
                // `read_link`, not `canonicalize`: the row says where this
                // name points, which is what `role remove` unlinks.
                (
                    std::fs::read_link(&role.dir)
                        .unwrap_or(role.dir)
                        .display()
                        .to_string(),
                    source::Missing::Nothing.state().to_owned(),
                )
            };
            wormhole_core::tui::RoleRow {
                name: role.name,
                from,
                state,
            }
        })
        .collect()
}

/// The whole recipe a manifest would run. One body, so what `add` shows,
/// what `show` shows and what the approval screen shows cannot drift.
pub(crate) fn preview_of(dir: &Path, source_line: &str) -> Result<String, String> {
    let path = dir.join(MANIFEST);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let manifest = manifest::parse(&text).map_err(|e| e.to_string())?;
    let image = paths::image_dir(&data_home(), &recipe::digest(&manifest.image));
    Ok(wormhole_core::tui::preview(
        &manifest,
        source_line,
        image.is_dir(),
    ))
}

/// The recipe of a role that is already here: a dry run for `--role`, and
/// the only way to read an approval screen again once it was answered.
pub(crate) fn recipe_of(name: &str) -> Result<String, String> {
    if let source::Names::Repo(_) = source::names(name) {
        return Err(
            "a repository is shown by `wormhole role add`, which fetches it first".to_owned(),
        );
    }
    let at = role_at(name, Fetch::Never)?;
    preview_of(&at.dir, &at.label)
}

/// Takes a role's name back: unlinks a local role, drops a pin's pointer.
/// Never deletes a recipe: the name is wormhole's, the directory is not.
pub(crate) fn uninstall(name: &str) -> Result<(), String> {
    if !source::is_usable_name(name) {
        return Err(source::unusable_name(name));
    }
    let slot = paths::role_dir(&config_home(), name);
    let removed = if slot.is_symlink() {
        std::fs::remove_file(&slot)
    } else {
        let pointer = slot.join(source::POINTER);
        match source::role_kind(slot.join(MANIFEST).is_file(), pointer.is_file()) {
            source::RoleKind::Pinned => {
                std::fs::remove_file(&pointer).and_then(|()| std::fs::remove_dir(&slot))
            }
            source::RoleKind::Written => {
                return Err(format!(
                    "role {name} is a directory you wrote, at {}; delete it yourself",
                    slot.display()
                ));
            }
            source::RoleKind::Absent => {
                return Err(format!(
                    "no role {name} in {}",
                    paths::roles_dir(&config_home()).display()
                ));
            }
        }
    };
    removed.map_err(|e| format!("cannot remove role {name}: {e}"))
}

/// Fetches a role out of a git repository, shows what it would run,
/// asks, and writes the pointer that makes `--role <name>` reach it.
/// Returns the name.
///
/// Everything expensive and everything human happens here. A launch
/// afterwards touches no network and asks no question.
fn add_pinned(reference: &str, name: Option<&str>) -> Result<String, String> {
    let pinned = source::parse_ref(reference).map_err(|e| e.to_string())?;
    let name = usable(match name {
        Some(name) => name.to_owned(),
        None => source::default_name(&pinned.url).map_err(|e| e.to_string())?,
    })?;
    let dir = paths::role_dir(&config_home(), &name);
    // A re-pin can change a role's grants and build shell under a name
    // already trusted, so it never happens quietly.
    match kind_of(&dir) {
        source::RoleKind::Pinned => {
            let old = read_pointer(&dir)?;
            if old == pinned {
                println!(
                    "role {name} is already pinned to {}",
                    source::short(&pinned.sha)
                );
                return Ok(name);
            }
            println!(
                "role {name} moves from {} to {}",
                source::short(&old.sha),
                source::short(&pinned.sha)
            );
        }
        source::RoleKind::Written => {
            return Err(format!(
                "role {name} is a directory you wrote, at {}; \
                 move it aside or pass --as <another name>",
                dir.display()
            ));
        }
        source::RoleKind::Absent => {}
    }

    fetch_and_approve(&data_home(), &pinned)?;

    let text = source::to_toml(&pinned)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    replace_file(&dir.join(source::POINTER), &text)
        .map_err(|e| format!("cannot write the pointer for role {name}: {e}"))?;
    Ok(name)
}

/// Fetches a pin if this host does not hold it, then shows what it would
/// run and asks. `Ok` only once the commit is both fetched and approved.
fn fetch_and_approve(data_home: &Path, pinned: &source::Source) -> Result<(), String> {
    let checkout = paths::checkout_dir(data_home, &pinned.sha);
    if !checkout.is_dir() {
        let _claim = crate::start::claim_build(data_home, &pinned.sha, "this role");
        if !checkout.is_dir() {
            fetch_pin(data_home, pinned)?;
        }
    }

    let approval = paths::approval_file(data_home, &pinned.sha);
    if approval.is_file() {
        return Ok(());
    }
    // Somebody else wrote this manifest. The screen is all that stands
    // between its `[image] build` lines and this machine.
    let preview = preview_of(&checkout, &source::describe(pinned))?;
    if !panel::confirm(&preview)? {
        return Err("not approved; nothing was installed".to_owned());
    }
    replace_file(&approval, pinned.url.as_bytes())
        .map_err(|e| format!("cannot record the approval: {e}"))
}

/// One commit of one repository, on disk.
///
/// `git` is what verifies it. Every object it receives is checked against
/// its own hash, so the commit id *is* the proof — no digest of ours to
/// keep, and nothing about the transport to trust. Assembled under
/// `.partial` and renamed, so a fetch that dies half-way leaves nothing a
/// later launch could mistake for a finished checkout.
fn fetch_pin(data_home: &Path, pinned: &source::Source) -> Result<(), String> {
    let checkout = paths::checkout_dir(data_home, &pinned.sha);
    let partial = paths::partial(&checkout);
    image::discard(&partial);
    image::create(&partial)?;

    let at = source::describe(pinned);
    println!("fetching {at}");
    let git = |args: &[&str]| {
        image::run(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&partial),
            &format!("fetch {at}"),
        )
    };
    let fetched = git(&["init", "--quiet"])
        .and_then(|()| git(&["fetch", "--quiet", "--depth", "1", &pinned.url, &pinned.sha]))
        .and_then(|()| git(&["checkout", "--quiet", "FETCH_HEAD"]))
        // The repository is what was wanted, not what was found in it. A
        // role is its manifest, and a checkout without one would otherwise
        // be diagnosed later, as a missing file with no hint of why.
        .and_then(|()| {
            if partial.join(MANIFEST).is_file() {
                Ok(())
            } else {
                Err(format!(
                    "{at} has no {MANIFEST} at its root, so it is not a role"
                ))
            }
        });
    if let Err(e) = fetched {
        image::discard(&partial);
        return Err(e);
    }
    // `.git` is the fetch's own bookkeeping, not the role. Removed so the
    // checkout is the role's files and nothing else.
    image::discard(&partial.join(".git"));
    image::finish(&partial, &checkout).map(|_| ())
}

/// Every commit a role here is pinned to, and whether every pin could be
/// read: what `gc` needs to say a checkout is still wanted.
pub(crate) fn pinned_commits() -> (std::collections::BTreeSet<String>, bool) {
    let mut complete = true;
    let commits = installed_roles()
        .into_iter()
        .filter(|role| role.pinned)
        .filter_map(|role| {
            let pinned = read_pointer(&role.dir);
            complete &= pinned.is_ok();
            pinned.ok().map(|pinned| pinned.sha)
        })
        .collect();
    (commits, complete)
}

/// Every role installed under the config dir, sorted by name.
pub(crate) fn installed_roles() -> Vec<Installed> {
    let dir = paths::roles_dir(&config_home());
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut roles: Vec<Installed> = read
        .filter_map(|entry| entry.ok())
        // Named before it is stat'd: an entry whose name cannot be typed
        // is not a role whatever it holds, and asking that first spares
        // two `join`s and two `stat`s per entry.
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        // One rule about what may name a role, checked by the reader as
        // well as by the writer. A directory put here by hand under a
        // name `role add` would have refused is not offered as a role.
        .filter(|(name, _)| source::is_usable_name(name))
        // A pointer counts, or a role fetched from a repository would be
        // installed, startable by name, and invisible to the one screen
        // that shows what is installed.
        //
        // The kind is kept rather than dropped: `role list` needs it, and
        // deciding it twice meant two more stats per role and an
        // unreachable "not a role" row.
        .filter_map(|(name, dir)| {
            let kind = kind_of(&dir);
            (kind != source::RoleKind::Absent).then_some(Installed {
                name,
                dir,
                pinned: kind == source::RoleKind::Pinned,
            })
        })
        .collect();
    roles.sort_by(|a, b| a.name.cmp(&b.name));
    roles
}

/// A resolved recipe: the manifest, where its files are, and the role it
/// came from.
pub(crate) struct Resolved {
    pub(crate) manifest: manifest::Manifest,
    /// What the manifest's relative paths (`instructions`, `hooks`)
    /// resolve against.
    pub(crate) dir: PathBuf,
    /// `None` for the workspace's own manifest, which the workspace path
    /// already names.
    pub(crate) role: Option<Role>,
}

pub(crate) struct Role {
    /// Where the role comes from: what decides whether two starts mean
    /// one box.
    pub(crate) source: String,
    /// The reference as the user wrote it: what the `ROLE` column shows
    /// and what `--role` gets handed back when the panel resumes the box.
    pub(crate) typed: String,
    /// The line saying which role was picked.
    pub(crate) label: String,
}

/// The manifest a box or build uses. An explicit `--role` is the user
/// speaking and wins; the workspace's own `wormhole.toml` is the default
/// and goes unsaid. Says which role it picked, so a box built from the
/// wrong manifest never has to be diagnosed from its contents.
pub(crate) fn resolve_manifest(role: Option<&str>) -> Resolved {
    let resolved = try_resolve_manifest(role).unwrap_or_else(|e| fail(&e));
    if let Some(role) = &resolved.role {
        println!("manifest: {}", role.label);
    }
    resolved
}

/// The same answer, for the one caller that must survive not getting it:
/// the panel, which draws on its own screen and has other rows to offer.
/// Every other caller is a command that has nothing else to do.
pub(crate) fn try_resolve_manifest(role: Option<&str>) -> Result<Resolved, String> {
    try_resolve_manifest_in(Path::new("."), role, Fetch::IfAsked)
}

/// Whether resolving a role may reach the network and ask a question.
///
/// A launch may: typing a pinned ref is a person asking for that commit
/// right now. A scan may not — `wormhole gc` reports what is already on
/// this machine, and a report that fetched a repository, took the whole
/// terminal for a confirm, and exited before printing a line would not be
/// a report. Asked here, at the edge, rather than inferred further down
/// from whether anyone happens to be watching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fetch {
    /// Fetch a pin this host does not have, when there is somebody to
    /// approve it.
    IfAsked,
    /// Read what is here and nothing else.
    Never,
}

/// The same answer for a workspace that is not the one we are standing
/// in. `gc` needs it: proving an image unreferenced means reading the
/// recipe of every box on this host, and those boxes belong to other
/// trees.
pub(crate) fn try_resolve_manifest_in(
    workspace: &Path,
    role: Option<&str>,
    fetch: Fetch,
) -> Result<Resolved, String> {
    let workspace_manifest = workspace.join(MANIFEST);
    // The flag is the user speaking; the file is a default. So a `--role`
    // wins outright, and only without one is the workspace's manifest
    // asked whether it hands its box to a role of its own.
    let named = match role {
        Some(role) => Some(role.to_owned()),
        None => workspace_role(&workspace_manifest)?,
    };
    let (dir, role) = if let Some(typed) = named {
        let at = role_at(&typed, fetch)?;
        let role = Role {
            source: at.source,
            typed,
            label: at.label,
        };
        (at.dir, Some(role))
    } else if workspace_manifest.is_file() {
        (workspace.to_path_buf(), None)
    } else {
        return Err(format!(
            "no {MANIFEST} in this workspace; write one or pick a role with --role"
        ));
    };
    let path = dir.join(MANIFEST);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let manifest = manifest::parse(&text).map_err(|e| e.to_string())?;
    Ok(Resolved {
        manifest,
        dir,
        role,
    })
}

/// The role this workspace's own manifest hands its box to, if it does.
///
/// Read before the manifest is parsed, because a manifest that names a
/// role carries no `[image]` and so is not a manifest this build could
/// parse at all. A workspace with no manifest names no role.
pub(crate) fn workspace_role(manifest: &Path) -> Result<Option<String>, String> {
    if !manifest.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(manifest)
        .map_err(|e| format!("cannot read {}: {e}", manifest.display()))?;
    manifest::names_a_role(&text).map_err(|e| e.to_string())
}

/// The directory `--role` names, whichever of the three ways it was
/// written. Asked in this order because the tests overlap: every remote
/// form carries a `/`, so the path rule would swallow all of them.
///
/// Resolution is total — a caller only ever receives a directory holding a
/// real `wormhole.toml`, never a pointer to one. Everything downstream
/// (the recipe digest, the preview, the seeds) can therefore treat a role
/// as a directory, exactly as it did before roles could live anywhere but
/// this machine.
fn role_at(role: &str, fetch: Fetch) -> Result<RoleAt, String> {
    match source::names(role) {
        source::Names::Repo(_) => {
            let pinned = source::parse_ref(role).map_err(|e| e.to_string())?;
            let name = source::default_name(&pinned.url).map_err(|e| e.to_string())?;
            // Typing a ref is a person asking for it right now, so a
            // launch may fetch and ask — when it was asked to, and when
            // there is somebody there to ask. `fetch_and_approve` is
            // idempotent, so an already-ready pin passes straight through.
            if fetch == Fetch::IfAsked && someone_is_present() {
                fetch_and_approve(&data_home(), &pinned)?;
            }
            Ok(pinned_at(&name, &pinned, checkout_for(&name, &pinned)?))
        }
        // A separator means the role's directory itself, wherever it is —
        // no install into the config dir needed to try one out.
        source::Names::Dir(_) => {
            let dir = PathBuf::from(role);
            Ok(RoleAt {
                source: source::dir_source(&canonical(&dir)),
                label: format!("role at {role}"),
                dir,
            })
        }
        source::Names::Installed(_) => {
            let dir = paths::role_dir(&config_home(), role);
            match kind_of(&dir) {
                source::RoleKind::Pinned => {
                    let pinned = read_pointer(&dir)?;
                    Ok(pinned_at(role, &pinned, checkout_for(role, &pinned)?))
                }
                source::RoleKind::Written => Ok(RoleAt {
                    source: source::dir_source(&canonical(&dir)),
                    label: format!("role {role} ({})", dir.display()),
                    dir,
                }),
                // Said here, where the name is still known. Left to the
                // manifest read below, a typo surfaced as a missing
                // `wormhole.toml` under a path the user never typed.
                source::RoleKind::Absent => Err(source::no_such_role(
                    role,
                    &paths::roles_dir(&config_home()).display().to_string(),
                    Path::new(role).join(MANIFEST).is_file(),
                )),
            }
        }
    }
}

/// A role reference, resolved: where its files are, what names it for as
/// long as it is the same role, and the one line that says which role was
/// picked.
///
/// Returned rather than announced, so a caller that only wants to read a
/// recipe — `wormhole role show` — does not get a line it never asked for
/// printed from inside the resolver.
pub(crate) struct RoleAt {
    pub(crate) dir: PathBuf,
    pub(crate) source: String,
    pub(crate) label: String,
}

fn pinned_at(name: &str, pinned: &source::Source, dir: PathBuf) -> RoleAt {
    RoleAt {
        dir,
        source: source::repo_source(&pinned.url),
        label: format!("role {name} pinned to {}", source::describe(pinned)),
    }
}

/// A role's directory, resolved through symlinks and relative parts, so
/// every spelling of one directory is one role and one box.
///
/// A path that cannot be resolved is left as it was written. The manifest
/// read that follows fails on it and names it, which is a better message
/// than anything invented here.
fn canonical(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned())
}

/// Whether anything wormhole asks will reach a human. Asked once, at the
/// edge, so that fetching and prompting are decided where the answer is
/// actually known rather than inferred deeper down.
///
/// A question nobody can see must never be treated as answered: without a
/// terminal, everything that would have asked refuses instead.
pub(crate) fn someone_is_present() -> bool {
    std::io::IsTerminal::is_terminal(&std::io::stdin())
}

/// The checkout a pin names, ready to start from.
///
/// It only ever reports; it never fetches and never asks. Both need a
/// person, and the person is at `wormhole role add` — a launch that
/// stopped to prompt would hang a scripted start on a question nobody
/// sees.
fn checkout_for(name: &str, pinned: &source::Source) -> Result<PathBuf, String> {
    let data_home = data_home();
    match pin_state(&data_home, &pinned.sha).refusal(name, pinned) {
        Some(refusal) => Err(refusal),
        None => Ok(paths::checkout_dir(&data_home, &pinned.sha)),
    }
}
