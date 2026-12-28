//! Roles: installing one, listing them, and resolving the manifest a
//! start uses: the workspace's own, or a role reached by name, by
//! directory, or by pinned commit.

use std::path::{Path, PathBuf};

use wormhole_core::{manifest, paths, recipe, source};

use crate::confined::Confined;
use crate::seed::SeededFiles;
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

/// A bare word here is a directory: an installed name is what `add`
/// makes, never what it takes.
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

/// Returns `(name, directory)`. A symlink, never a copy: the directory
/// is the role. Nothing is approved: a directory can change right after
/// any approval.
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

/// For the panel. A repository is refused: only a typed `role add` asks
/// for the approval a stranger's recipe needs.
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

fn pin_state(data_home: &Path, sha: &str) -> source::Missing {
    source::missing(
        paths::checkout_dir(data_home, sha).is_dir(),
        paths::approval_file(data_home, sha).is_file(),
    )
}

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

/// One body, so `add`, `show` and the approval screen cannot show
/// different recipes.
pub(crate) fn preview_of(dir: &Path, source_line: &str) -> Result<String, String> {
    let text = read_recipe(dir)?;
    let manifest = manifest::parse(&text).map_err(|e| e.to_string())?;
    let files = SeededFiles::read(dir, &manifest)?;
    let image = paths::image_dir(&data_home(), &recipe::digest(&manifest.image));
    let ssh_hosts = manifest
        .access
        .ssh
        .as_ref()
        .map_or(&[][..], |ssh| ssh.hosts.as_slice());
    Ok(preview_text(&PreviewInput {
        manifest: &manifest,
        files: &files,
        label: source_line,
        image_ready: image.is_dir(),
        credentials: manifest.access.credentials,
        ssh_hosts,
        ssh_key: manifest
            .access
            .ssh
            .as_ref()
            .and_then(|ssh| ssh.key.as_deref()),
        env_extra: &[],
        command: None,
    }))
}

/// The one read of a recipe. A link out of its folder is refused: a box
/// may own the folder, and an approval names the file, not a target.
fn read_recipe(dir: &Path) -> Result<String, String> {
    Confined::beneath(dir)?
        .read_text(MANIFEST)?
        .ok_or_else(|| format!("cannot read {}: no such file", dir.join(MANIFEST).display()))
}

/// Where a manifest is, however it was reached: `.`, a link, a full path.
fn placed(dir: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(dir)
        .map(|dir| dir.join(MANIFEST))
        .map_err(|e| format!("cannot resolve {}: {e}", dir.display()))
}

pub(crate) fn preview(text: &str, source_line: &str) -> Result<String, String> {
    let manifest = manifest::parse(text).map_err(|e| e.to_string())?;
    let image = paths::image_dir(&data_home(), &recipe::digest(&manifest.image));
    let files = SeededFiles::default();
    let ssh_hosts = manifest
        .access
        .ssh
        .as_ref()
        .map_or(&[][..], |ssh| ssh.hosts.as_slice());
    Ok(preview_text(&PreviewInput {
        manifest: &manifest,
        files: &files,
        label: source_line,
        image_ready: image.is_dir(),
        credentials: manifest.access.credentials,
        ssh_hosts,
        ssh_key: manifest
            .access
            .ssh
            .as_ref()
            .and_then(|ssh| ssh.key.as_deref()),
        env_extra: &[],
        command: None,
    }))
}

/// The facts a start will run with, which the approval screen shows.
pub(crate) struct PreviewInput<'a> {
    pub(crate) manifest: &'a manifest::Manifest,
    pub(crate) files: &'a SeededFiles,
    pub(crate) label: &'a str,
    pub(crate) image_ready: bool,
    pub(crate) credentials: manifest::Credentials,
    pub(crate) ssh_hosts: &'a [String],
    pub(crate) ssh_key: Option<&'a str>,
    pub(crate) env_extra: &'a [String],
    pub(crate) command: Option<&'a [String]>,
}

/// Renders the one preview every screen uses.
pub(crate) fn preview_text(input: &PreviewInput<'_>) -> String {
    let files = input.files.preview_files();
    wormhole_core::tui::preview(&wormhole_core::tui::Preview {
        manifest: input.manifest,
        source: input.label,
        image_ready: input.image_ready,
        credentials: input.credentials,
        ssh_hosts: input.ssh_hosts,
        ssh_key: input.ssh_key,
        env_extra: input.env_extra,
        command: input.command,
        files: &files,
    })
}

pub(crate) fn recipe_of(name: &str) -> Result<String, String> {
    if let source::Names::Repo(_) = source::names(name) {
        return Err(
            "a repository is shown by `wormhole role add`, which fetches it first".to_owned(),
        );
    }
    let at = role_at(name, Fetch::Never)?;
    preview_of(&at.dir, &at.label)
}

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

/// Returns the role's name.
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

/// `Ok` only once the commit is both fetched and approved.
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
    // The approval is all that stands between a stranger's
    // `[image] build` lines and this machine.
    let preview = preview_of(&checkout, &source::describe(pinned))?;
    if !panel::confirm(&preview)? {
        return Err("not approved; nothing was installed".to_owned());
    }
    replace_file(&approval, pinned.url.as_bytes())
        .map_err(|e| format!("cannot record the approval: {e}"))
}

/// `git` checks every object against its own hash, so the commit id is
/// the proof. Assembled under `.partial` and renamed, so a fetch that
/// dies leaves nothing a launch could take for a finished checkout.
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
        .and_then(|()| git(&["fetch", "-q", "--depth=1", "--", &pinned.url, &pinned.sha]))
        .and_then(|()| git(&["checkout", "--quiet", "FETCH_HEAD"]))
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
    // `.git` is the fetch's bookkeeping, not the role.
    image::discard(&partial.join(".git"));
    image::finish(&partial, &checkout).map(|_| ())
}

/// Every commit a role here is pinned to, and whether every pointer
/// could be read.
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

pub(crate) fn installed_roles() -> Vec<Installed> {
    let dir = paths::roles_dir(&config_home());
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut roles: Vec<Installed> = read
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        // The rule `role add` holds names to: a directory put here by
        // hand under a refused name is not a role.
        .filter(|(name, _)| source::is_usable_name(name))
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

pub(crate) struct Resolved {
    pub(crate) manifest: manifest::Manifest,
    /// `None` for the workspace's own manifest.
    pub(crate) role: Option<Role>,
    pub(crate) approval: Approval,
    /// The files the manifest names, read once and approved with it.
    pub(crate) files: SeededFiles,
}

/// What a person must have agreed to before this recipe runs: every
/// manifest and every file it names on this machine, by place and bytes.
/// A box can write its workspace, and a role kept in a directory can
/// change at any time. A pinned role was approved by its commit.
pub(crate) struct Approval {
    read: Vec<(PathBuf, Vec<u8>)>,
    label: String,
    recipe: PathBuf,
}

impl Approval {
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    fn missing(&self, data_home: &Path) -> Vec<PathBuf> {
        self.read
            .iter()
            .map(|(file, bytes)| paths::file_approval(data_home, file, bytes))
            .filter(|approval| !approval.is_file())
            .collect()
    }

    /// Records that the recipe was read and agreed to, as it now reads.
    pub(crate) fn record(&self, data_home: &Path) -> Result<(), String> {
        self.missing(data_home).iter().try_for_each(|approval| {
            replace_file(approval, self.recipe.display().to_string())
                .map_err(|e| format!("cannot record the approval: {e}"))
        })
    }

    /// Asks where somebody can be asked, refuses where nobody can: a
    /// start that prompted off a terminal would hang on a question nobody
    /// sees.
    pub(crate) fn ask(&self, data_home: &Path, shown: &PreviewInput<'_>) -> Result<(), String> {
        if self.missing(data_home).is_empty() {
            return Ok(());
        }
        if !someone_is_present() {
            return Err(format!(
                "{} has not been approved as it now reads; start it once on a \
                 terminal, where wormhole shows what it grants and asks",
                self.recipe.display()
            ));
        }
        let input = PreviewInput {
            manifest: shown.manifest,
            files: shown.files,
            label: &self.label,
            image_ready: shown.image_ready,
            credentials: shown.credentials,
            ssh_hosts: shown.ssh_hosts,
            ssh_key: shown.ssh_key,
            env_extra: shown.env_extra,
            command: shown.command,
        };
        if !panel::confirm(&preview_text(&input))? {
            return Err("not approved; nothing was started".to_owned());
        }
        self.record(data_home)
    }
}

pub(crate) struct Role {
    /// What decides whether two starts mean one box.
    pub(crate) source: String,
    /// The reference as the user wrote it: what `--role` is handed back
    /// when the panel resumes the box.
    pub(crate) typed: String,
    /// The line saying which role was picked.
    pub(crate) label: String,
}

pub(crate) fn resolve_manifest(role: Option<&str>) -> Resolved {
    let resolved = try_resolve_manifest(role).unwrap_or_else(|e| fail(&e));
    if let Some(role) = &resolved.role {
        println!("manifest: {}", role.label);
    }
    resolved
}

pub(crate) fn try_resolve_manifest(role: Option<&str>) -> Result<Resolved, String> {
    try_resolve_manifest_in(Path::new("."), role, Fetch::IfAsked)
}

/// Whether resolving a role may reach the network and ask a question. A
/// launch may; a scan such as `gc` may not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fetch {
    /// Fetch a pin this host lacks, when somebody is there to approve it.
    IfAsked,
    /// Read what is here and nothing else.
    Never,
}

pub(crate) fn try_resolve_manifest_in(
    workspace: &Path,
    role: Option<&str>,
    fetch: Fetch,
) -> Result<Resolved, String> {
    // The workspace's own file is read only when no `--role` was typed,
    // and then it is part of what is approved, whether it is a recipe or
    // one line naming a role: which role a workspace runs is policy too.
    let own = match role {
        None => Confined::beneath(workspace)?.read_text(MANIFEST)?,
        Some(_) => None,
    };
    // Asked before the manifest is parsed: one that names a role carries
    // no `[image]`, so it would not parse.
    let named = match (role, &own) {
        (Some(role), _) => Some(role.to_owned()),
        (None, Some(text)) => manifest::names_a_role(text).map_err(|e| e.to_string())?,
        (None, None) => None,
    };
    let mut read = Vec::new();
    if let Some(text) = &own {
        read.push((placed(workspace)?, text.as_bytes().to_vec()));
    }
    let (dir, role, text, pinned) = match (named, own) {
        (Some(typed), _) => {
            let at = role_at(&typed, fetch)?;
            let text = read_recipe(&at.dir)?;
            if !at.pinned {
                read.push((placed(&at.dir)?, text.as_bytes().to_vec()));
            }
            let role = Role {
                source: at.source,
                typed,
                label: at.label,
            };
            (at.dir, Some(role), text, at.pinned)
        }
        (None, Some(text)) => (workspace.to_path_buf(), None, text, false),
        (None, None) => {
            return Err(format!(
                "no {MANIFEST} in this workspace; write one or pick a role with --role"
            ));
        }
    };
    let manifest = manifest::parse(&text).map_err(|e| e.to_string())?;
    let files = if fetch == Fetch::IfAsked {
        let files = SeededFiles::read(&dir, &manifest)?;
        if !pinned {
            read.extend(files.approval_files());
        }
        files
    } else {
        SeededFiles::default()
    };
    let approval = Approval {
        read,
        recipe: dir.join(MANIFEST),
        label: role.as_ref().map_or_else(
            || crate::WORKSPACE_LABEL.to_owned(),
            |role| role.label.clone(),
        ),
    };
    Ok(Resolved {
        manifest,
        role,
        approval,
        files,
    })
}

/// Always the directory of a role's files, never a pointer to one.
fn role_at(role: &str, fetch: Fetch) -> Result<RoleAt, String> {
    match source::names(role) {
        source::Names::Repo(_) => {
            let pinned = source::parse_ref(role).map_err(|e| e.to_string())?;
            let name = source::default_name(&pinned.url).map_err(|e| e.to_string())?;
            // A pin already fetched and approved passes straight through.
            if fetch == Fetch::IfAsked && someone_is_present() {
                fetch_and_approve(&data_home(), &pinned)?;
            }
            Ok(pinned_at(&name, &pinned, checkout_for(&name, &pinned)?))
        }
        source::Names::Dir(_) => {
            let dir = PathBuf::from(role);
            Ok(RoleAt {
                source: source::dir_source(&canonical(&dir)),
                label: format!("role at {role}"),
                dir,
                pinned: false,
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
                    pinned: false,
                }),
                source::RoleKind::Absent => Err(source::no_such_role(
                    role,
                    &paths::roles_dir(&config_home()).display().to_string(),
                    Path::new(role).join(MANIFEST).is_file(),
                )),
            }
        }
    }
}

pub(crate) struct RoleAt {
    pub(crate) dir: PathBuf,
    pub(crate) source: String,
    pub(crate) label: String,
    /// A fetched commit, approved when it was added.
    pinned: bool,
}

fn pinned_at(name: &str, pinned: &source::Source, dir: PathBuf) -> RoleAt {
    RoleAt {
        dir,
        source: source::repo_source(&pinned.url),
        label: format!("role {name} pinned to {}", source::describe(pinned)),
        pinned: true,
    }
}

/// Canonical, so every spelling of one directory is one role and one
/// box. A path that cannot be resolved is left as written: the manifest
/// read that follows fails on it and names it.
fn canonical(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned())
}

/// Whether a question would reach a person: drawn on a terminal and
/// answered from one. Otherwise whatever would have asked refuses.
pub(crate) fn someone_is_present() -> bool {
    use std::io::IsTerminal as _;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// Only reports: never fetches, never asks. A prompt here would hang a
/// scripted start.
fn checkout_for(name: &str, pinned: &source::Source) -> Result<PathBuf, String> {
    let data_home = data_home();
    match pin_state(&data_home, &pinned.sha).refusal(name, pinned) {
        Some(refusal) => Err(refusal),
        None => Ok(paths::checkout_dir(&data_home, &pinned.sha)),
    }
}
