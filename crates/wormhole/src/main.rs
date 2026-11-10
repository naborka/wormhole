mod boundary;
mod confined;
mod image;
mod lock;
mod panel;
mod probes;
mod roles;
mod seccomp;
mod seed;
mod terminfo;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use nix::fcntl::Flock;

use crate::confined::Confined;
use wormhole_core::{
    boxenv, doctor, gc, help, home, launch, limits_cgroup, manifest, paths, registry, run, tui,
};

const MANIFEST: &str = "wormhole.toml";

/// The instructions every box hands its agent, whatever the role. Baked
/// into the binary so every workspace gets them without carrying a copy.
const DEFAULT_INSTRUCTIONS: &str = include_str!("../../../AGENT.md");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // Asked for, so it goes to stdout and exits 0 — a page you have to
        // redirect stderr to read is a page nobody pipes anywhere.
        Some("help" | "--help" | "-h") => {
            print!("{}", help::page());
            std::process::exit(0);
        }
        // Asked for, so it prints to stdout and exits 0. A person checking
        // which wormhole they have, or a bug report quoting it, wants a
        // plain line and a zero exit, not a refusal's usage wall.
        Some("version" | "--version" | "-V") => {
            println!("wormhole {}", wormhole_core::VERSION);
            std::process::exit(0);
        }
        Some("doctor") => {
            let verdict = doctor::evaluate(probes::run_all());
            print!("{verdict}");
            std::process::exit(verdict.status.exit_code());
        }
        Some("build") => build(&args[1..]),
        Some("box") => run_box(&args[1..]),
        Some("role") => roles::role_cmd(&args[1..]),
        Some("init") => init_cmd(&args[1..]),
        Some("stop") => stop_cmd(&args[1..]),
        Some("remove") => remove_cmd(&args[1..]),
        Some("reset") => reset_cmd(&args[1..]),
        Some("rename") => rename_cmd(&args[1..]),
        Some("gc") => gc_cmd(&args[1..]),
        Some("ps") => ps(&args[1..]),
        Some("attach") => attach(&args[1..]),
        Some("secret") => secret_cmd(&args[1..]),
        None => tui(),
        // The boundary on its own, with no manifest: what the kernel tests
        // drive. Its flags are the `__boxed` round trip's, not anybody's.
        Some("__run") => match run::parse_args(&args[1..]) {
            Ok(run_args) => std::process::exit(boundary::run(
                &run_args,
                None,
                None,
                &limits_cgroup::Limits::default(),
            )),
            Err(e) => usage(&e.to_string()),
        },
        Some("__boxed") => boundary::boxed_child(&args[1..]),
        Some("__build") => boundary::boxed_build(&args[1..]),
        Some("__probe") => match args.get(1) {
            Some(name) => probes::child_probe(name),
            None => usage("__probe needs a name"),
        },
        _ => usage("unknown command"),
    }
}

/// Builds the image this workspace's manifest describes, or reports that
/// it is already built. Two caches: the fetched rootfs under its tarball
/// digest, the installed image under its recipe digest.
fn build(args: &[String]) -> ! {
    let parsed = run::parse_box_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    if parsed.command.is_some() || !parsed.env.is_empty() {
        usage("usage: wormhole build [--role <name|dir|ref>]");
    }
    let resolved = roles::resolve_manifest(parsed.role.as_deref());
    let image = ensure_image(&resolved.manifest, &data_home());
    println!("image ready: {}", image.display());
    std::process::exit(0);
}

/// What the workspace's own manifest is called on any screen that says
/// which recipe it picked. One text, so `init`, the panel and a launch
/// cannot drift by a word — the tests assert on it.
pub const WORKSPACE_LABEL: &str = "wormhole.toml (this workspace)";

/// The starter recipe, kept as one file so the binary that writes it and
/// the handbook that prints it can never disagree about what a new
/// workspace gets.
const STARTER: &str = include_str!("../../../templates/wormhole.toml");

/// `wormhole init`: put a working manifest in this workspace.
///
/// The wall used to be here rather than anywhere interesting — a person
/// had to source a rootfs URL and its sixty-four hex characters before
/// anything at all would run.
fn init_cmd(args: &[String]) -> ! {
    if !args.is_empty() {
        usage("usage: wormhole init");
    }
    let path = PathBuf::from(MANIFEST);
    // Never over an existing one. It is somebody's recipe and there is no
    // undo; wormhole writes into the workspace exactly once, here.
    if path.exists() {
        fail(&format!(
            "this workspace already has a {MANIFEST}; \
             `wormhole box` starts a box from it"
        ));
    }
    std::fs::write(&path, STARTER)
        .unwrap_or_else(|e| fail(&format!("cannot write {MANIFEST}: {e}")));
    // The same screen every install shows. What `init` writes grants a
    // credential and runs shell on this machine when the image is built,
    // so it is read out rather than left for somebody to find.
    print!("{}", roles::preview_of(Path::new("."), WORKSPACE_LABEL));
    println!("wrote {MANIFEST}; `wormhole box` starts a box from it");
    std::process::exit(0);
}

/// The image this manifest describes, built here if nothing has built it
/// yet. Every launch goes through this: `wormhole build`, a box, a group's
/// members. An image is what a box is made of, so producing one is
/// wormhole's work — a launch that stopped to tell the user to run another
/// command was making them the build system.
///
/// Building is claimed by the digest of what is being built, and waited
/// for rather than refused. Two starts wanting one image is ordinary now
/// that a box builds its own, and both assemble the same `.partial`
/// directory: without the claim the loser would write into the winner's
/// work, and the box that came second would start from an image half made
/// of somebody else's.
fn ensure_image(manifest: &manifest::Manifest, data_home: &Path) -> PathBuf {
    let recipe = manifest::recipe_digest(manifest);
    let image = paths::image_dir(data_home, &recipe);
    if image.is_dir() {
        return image;
    }
    let _claim = claim_build(data_home, &recipe, "this image");
    // Asked again, because waiting for the claim may have been waiting for
    // exactly this image to be built.
    if image.is_dir() {
        return image;
    }

    println!("no image for this manifest yet; building it");
    // The base is shared by every manifest naming the same tarball, so it
    // is claimed by its own digest rather than by this recipe's.
    let base = {
        let _claim = claim_build(data_home, &manifest.image.base_sha256, "this rootfs");
        image::ensure_base(manifest, data_home).unwrap_or_else(|e| fail(&e))
    };
    // Before the copy, so a recipe naming bytes that do not exist — or
    // that arrive wrong — costs nothing and leaves nothing behind.
    let artifacts = fetch_artifacts(manifest, data_home);
    let partial = paths::partial(&image);
    image::copy(&base, &partial).unwrap_or_else(|e| fail(&e));

    if let Some(script) = manifest::build_script(manifest) {
        println!("installing into {}", partial.display());
        let ca = seed::host_ca(manifest)
            .unwrap_or_else(|e| fail(&e))
            .inspect(|bundle| {
                println!("the build trusts host CA bundle {bundle}");
            });
        if let Err(e) = boundary::build_in(&partial, &script, manifest.access.dns, &artifacts, ca) {
            image::discard(&partial);
            fail(&e);
        }
    }
    image::finish(&partial, &image).unwrap_or_else(|e| fail(&e))
}

/// Every artifact the recipe names, fetched on the host and proved, as
/// `(host file, path in the box)`.
///
/// The fetch is the host's because the host is where a resolver, a proxy
/// and a trust store already work. What reaches the build box is bytes
/// whose digest the recipe fixed, so the box needs no route to them and
/// nothing about the transport has to be trusted.
fn fetch_artifacts(manifest: &manifest::Manifest, data_home: &Path) -> Vec<(String, String)> {
    manifest
        .image
        .artifacts
        .iter()
        .map(|artifact| {
            // Claimed by the artifact's own digest, like the base is by
            // its tarball's: two builds wanting one file fetch it once,
            // and the second reads what the first proved. Without it both
            // write one `.partial` and neither digest matches.
            let file = {
                let _claim = claim_build(data_home, &artifact.sha256, "this artifact");
                image::ensure_artifact(&artifact.url, &artifact.sha256, data_home)
                    .unwrap_or_else(|e| fail(&e))
            };
            (file.display().to_string(), artifact.into.clone())
        })
        .collect()
}

/// Claims the right to build what `digest` names, waiting for whoever is
/// building it now. Held until the returned lock is dropped.
pub(crate) fn claim_build(data_home: &Path, digest: &str, what: &str) -> Flock<std::fs::File> {
    let file = paths::build_lock(data_home, digest);
    lock::wait_for_lock(&file, &format!("another wormhole is building {what}"))
        .unwrap_or_else(|e| fail(&e))
}

/// The product a multi-run start did not name. On a terminal, the same
/// list `n` in the panel already shows; off one, `--run` is the answer.
fn pick_product(names: &[String]) -> String {
    if !roles::someone_is_present() {
        fail(&manifest::need_run(names));
    }
    match panel::choose_from(tui::RUN_HEADING, names).unwrap_or_else(|e| fail(&e)) {
        Some(index) => names[index].clone(),
        None => fail(&manifest::need_run(names)),
    }
}

/// Runs this workspace's agent in a fresh copy of its image. The copy is
/// thrown away afterwards, so nothing the agent does can reach the image
/// the next box starts from. Any command after `--` replaces the agent.
fn run_box(args: &[String]) -> ! {
    let parsed = run::parse_box_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();

    let workspace = here();

    // A box named outright is claimed before anything else, so a refusal
    // costs nothing: which box it is was already said, and resolving a
    // role first could fetch over the network and stop to ask a human on
    // the way to `box X is already running`.
    let named = parsed
        .id
        .as_deref()
        .map(|id| lock::claim_named(&data_home, &workspace, id));
    let named_record = named
        .as_ref()
        .and_then(|claim| claim.target.record.as_ref());

    // A named box starts from the role it was made from, never from
    // whatever the directory it was named in holds.
    if let Some(refusal) =
        named_record.and_then(|record| home::refused_elsewhere(record, &workspace))
    {
        fail(&refusal);
    }
    let role = parsed
        .role
        .clone()
        .or_else(|| named_record.and_then(home::Record::role_ref));

    // Which role this is has to be settled before the search for a box to
    // resume: `--role alphaca` and `--role ./roles/alphaca` name one role,
    // and only resolving them says so.
    let resolved = roles::resolve_manifest(role.as_deref());
    if let Some(refusal) =
        named_record.and_then(|record| home::refused_as(record, resolved.source.as_deref()))
    {
        fail(&refusal);
    }
    // A box made from a workspace's own file runs only in that workspace,
    // and a cloned repository must not decide how far its box reaches.
    if resolved.source.is_none() && resolved.manifest.agent.resume == manifest::Resume::Anywhere {
        fail(&format!(
            "this workspace's {MANIFEST} says resume = \"anywhere\", but a box made \
             from a workspace's own {MANIFEST} runs only there; that line belongs in a role"
        ));
    }

    // `--id` already names the box, so its recorded product is the one
    // this start runs unless `--run` says otherwise — and a disagreement
    // is a refusal, not a silent switch of the home's agent.
    let recorded = named_record.and_then(|record| record.agent.clone());
    let mut requested = parsed.run.clone().or(recorded.clone());
    let roles::Resolved {
        manifest,
        dir: manifest_dir,
        source: role_source,
        typed: role_typed,
        ..
    } = resolved;
    // A new box with several products and no `--run` has nothing to
    // resume, so the product is asked before the box exists. `--id` and
    // `--run` already named one; a single product is not a choice.
    if requested.is_none()
        && parsed.new
        && let Some(names) = tui::pick_run(&manifest)
    {
        requested = Some(pick_product(names));
    }
    let unbound = requested.is_none() && tui::pick_run(&manifest).is_some();
    let mut manifest = if unbound {
        manifest
    } else {
        manifest::bound(manifest, requested.as_deref()).unwrap_or_else(|e| fail(&e.to_string()))
    };
    if !unbound
        && let Some(refusal) =
            manifest::product_mismatch(recorded.as_deref(), manifest.agent.product())
    {
        fail(&refusal);
    }

    // Which box this is. A workspace holds as many as you make: this
    // resumes the most recently used one that is free, or starts another.
    // The root is thrown away, the home is kept — per box, so each keeps
    // its own history, settings, logins and installed toolchain.
    //
    // Held until this process exits — `exit` runs no destructor, so the
    // kernel is what ends it.
    let lock::Claim {
        target:
            home::Target {
                id: box_id,
                key: box_key,
                ..
            },
        lock: _claim,
    } = named.unwrap_or_else(|| {
        lock::claim_free(
            &data_home,
            &workspace,
            parsed.new,
            home::Wanted {
                source: role_source.as_deref(),
                typed: role_typed.as_deref(),
                run: if unbound {
                    None
                } else {
                    manifest.agent.product()
                },
            },
            manifest.agent.resume,
        )
    });
    if unbound {
        requested = read_record(&data_home, &box_key)
            .ok()
            .and_then(|record| record.agent)
            .or_else(|| tui::pick_run(&manifest).map(pick_product));
        manifest = manifest::bound(manifest, requested.as_deref())
            .unwrap_or_else(|e| fail(&e.to_string()));
    }

    // What this box answers to besides its id. `--as` renames it; without
    // one the box keeps the name it already had. Settled before anything
    // is built, because one name on two boxes would make `attach` guess.
    let box_alias = box_alias(&data_home, &box_key, &box_id, parsed.alias.as_deref());

    // Before the home and the image: a login this start cannot deliver is
    // not something to find out after a build.
    let credentials = parsed.credentials.unwrap_or(manifest.access.credentials);
    if let Some(refusal) = manifest::credentials_refusal(&manifest, credentials) {
        fail(&refusal);
    }

    let home = paths::home_dir(&data_home, &box_key);
    std::fs::create_dir_all(&home)
        .unwrap_or_else(|e| fail(&format!("cannot create box home {}: {e}", home.display())));
    // The environment is settled — and refused — before anything is built
    // or claimed: a start missing a value it was asked for costs nothing
    // but the line that says so. The box is told which terminal it is in
    // only once it can look that terminal up, hence `carried` after the
    // home exists.
    let kept = Confined::beneath(&home).unwrap_or_else(|e| fail(&e));
    let host = terminfo::carried(host_env(), &kept);
    let declared = manifest::declarations(&manifest);
    let store = read_secrets();
    let mut baked = boxenv::resolve(&declared, &parsed.env, &host, &store);
    // An answer lands in the store, and the store is re-resolved — the
    // resolution rule has one body, and this is not a second one.
    if let Some(store) = ask_secrets(&declared, &baked, store) {
        baked = boxenv::resolve(&declared, &parsed.env, &host, &store);
    }
    refuse_unfilled(&parsed.env, &baked);
    if let Some(line) = boxenv::start_line(&baked) {
        println!("{line}");
    }

    let image = ensure_image(&manifest, &data_home);

    let command = match parsed.command {
        None => manifest::launch_command(&manifest).unwrap_or_else(|e| fail(&e.to_string())),
        Some(command) => command,
    };

    // One directory per box, named by the process that owns it, so two
    // boxes in the same workspace never write to each other's root. It
    // holds the throwaway root copy and the registry entry `wormhole ps`
    // reads, and it goes away with the box. Claimed here, before the
    // multi-second root copy: the entry is what makes the check above true
    // for the box starting next.
    let box_dir = paths::box_dir(&data_home, std::process::id());
    std::fs::create_dir_all(&box_dir)
        .unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", box_dir.display())));
    register_box(
        &box_dir,
        registry::Entry {
            pid: std::process::id(),
            box_id: box_id.clone(),
            key: Some(box_key.clone()),
            workspace: workspace.clone(),
            image: image.display().to_string(),
            agent: manifest.agent.product().map(str::to_owned),
            name: manifest.name.clone(),
            alias: box_alias.clone(),
            started_unix: now_unix(),
        },
    );

    // The box's own record, host-side, beside its claim. A home is named
    // by a digest, and a digest cannot be inverted: without this nothing
    // could say which workspace a home belongs to, list it for resuming,
    // or tell whether it is still wanted.
    let now = now_unix();
    write_record(
        &data_home,
        home::Record {
            key: box_key.clone(),
            id: box_id.clone(),
            workspace: workspace.clone(),
            earlier: Vec::new(),
            role: role_typed,
            source: role_source,
            alias: box_alias.clone(),
            name: manifest.name.clone(),
            agent: manifest.agent.product().map(str::to_owned),
            created_unix: now,
            started_unix: now,
        },
    );
    let source = Confined::beneath(&manifest_dir).unwrap_or_else(|e| fail(&e));
    let shared_credentials = seed::home(
        &kept,
        &seed::Seeds {
            manifest: &manifest,
            source: &source,
            workspace: &workspace,
            credentials,
        },
    )
    .unwrap_or_else(|e| fail(&e));
    if manifest.access.dns.is_none() && !Path::new("/etc/resolv.conf").exists() {
        fail("the host has no /etc/resolv.conf; set [access] dns");
    }

    // A read-only root needs no copy at all — that is the whole of what it
    // buys. The image is shared by every box using it, and read-only is
    // what makes sharing safe rather than merely fast.
    let root = match manifest.runtime.rootfs {
        run::RootMode::Readonly => image.clone(),
        run::RootMode::Copy => {
            let copy = box_dir.join("root");
            image::copy(&image, &copy).unwrap_or_else(|e| fail(&e));
            copy
        }
    };

    let run_args = run::RunArgs {
        grants: manifest
            .access
            .grants
            .iter()
            .map(|g| seed::expand_home(g))
            .collect::<Result<_, _>>()
            .unwrap_or_else(|e| fail(&e)),
        shared_credentials,
        dns: manifest.access.dns,
        image: Some(root.display().to_string()),
        pidfile: Some(box_dir.join("init.pid").display().to_string()),
        ca: seed::host_ca(&manifest)
            .unwrap_or_else(|e| fail(&e))
            .inspect(|bundle| println!("trusting host CA bundle {bundle}")),
        artifacts: Vec::new(),
        root: manifest.runtime.rootfs,
        command,
    };
    // What the box was handed beyond the baseline, as the last line before
    // the agent takes the terminal.
    if let Some(banner) = launch::banner(&run_args) {
        println!("{banner}");
    }
    write_baked_env(&box_dir, &baked);
    let code = boundary::run(
        &run_args,
        Some(&boxenv::to_env(&baked)),
        Some(&home),
        &manifest.limits,
    );
    image::discard(&box_dir);
    std::process::exit(code);
}

/// Every box this host keeps, read from the homes that hold them, and
/// what could not be read. A home that cannot be read is set aside rather
/// than taking the whole listing down: one bad directory must not hide the
/// rest. The homes directory itself is the exception, for the same reason
/// the registry is: nothing kept there could be listed, and "no boxes"
/// would be a lie.
fn kept_boxes(data_home: &Path) -> Result<Kept, String> {
    let homes = paths::homes_dir(data_home);
    let mut kept = Kept::default();
    let dir = match std::fs::read_dir(&homes) {
        Ok(dir) => dir,
        // Nothing has been kept yet, which is not a problem with anything.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(kept),
        Err(e) => return Err(format!("cannot read {}: {e}", homes.display())),
    };
    for entry in dir.flatten() {
        let Ok(key) = entry.file_name().into_string() else {
            continue;
        };
        match read_record(data_home, &key) {
            Ok(record) => kept.records.push(record),
            Err(problem) => kept.problems.push(problem),
        }
        kept.keys.push(key);
    }
    Ok(kept)
}

/// One walk of the homes: the records that could be read, the key of
/// every home — `home::target` names a box whose record cannot be read by
/// it — and what could not be read.
#[derive(Default)]
pub(crate) struct Kept {
    pub(crate) records: Vec<home::Record>,
    pub(crate) keys: Vec<String>,
    pub(crate) problems: Vec<String>,
}

/// One box's record, or why it could not be read.
///
/// The host's copy when there is one, and only then what an older
/// wormhole left in the home: its record, or before boxes had ids, the
/// bare workspace stamp, read as that workspace's first box. Both are
/// moved out at the box's next start.
///
/// The reason is returned, never printed: the panel calls this every
/// second while it owns the terminal, and a reader that writes there
/// draws over the screen.
fn read_record(data_home: &Path, key: &str) -> Result<home::Record, String> {
    let file = paths::record_file(data_home, key);
    match std::fs::read_to_string(&file) {
        Ok(text) => return home::parse(&text, key).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    }
    let home = paths::home_dir(data_home, key);
    let legacy = |file| {
        Confined::beneath(&home)
            .and_then(|kept| kept.read_text(file))
            .ok()
            .flatten()
    };
    if let Some(text) = legacy(home::LEGACY_RECORD) {
        return home::parse(&text, key).map_err(|e| format!("{}: {e}", home.display()));
    }
    legacy(home::LEGACY_STAMP)
        .and_then(|stamped| home::from_legacy(&home, &stamped))
        .ok_or_else(|| format!("{} holds no box record", home.display()))
}

/// Says once, on stderr, what a scan could not read. Every surface but
/// the panel reports this way; the panel draws them on its own screen.
fn report_problems(problems: &[String]) {
    for problem in problems {
        eprintln!("wormhole: {problem}");
    }
}

/// Writes the box's own record, fresh on every start: what it is, where it
/// works and when it last ran, so `ps --all` can list it and `--id` can
/// bring it back. The first start's time and every workspace it ran in
/// before are kept.
///
/// Takes the record whole: three `Option<&str>` in a row once let a start
/// file its name as its role's identity, and named fields cannot be passed
/// in the wrong order.
fn write_record(data_home: &Path, record: home::Record) {
    let record = match read_record(data_home, &record.key) {
        Ok(kept) => home::Record {
            created_unix: Some(kept.created_unix)
                .filter(|created| *created != 0)
                .unwrap_or(record.created_unix),
            earlier: kept.ran_in(&record.workspace).earlier,
            ..record
        },
        Err(_) => record,
    };
    write_box_record(data_home, &record).unwrap_or_else(|e| fail(&e));
}

/// Writes this box's registry entry beside its root copy. A failure here
/// is loud: a box that cannot be listed would undermine everything N7+
/// builds on it.
///
/// In one step, because every other wormhole on the host scans this file
/// while we write it: a reader that caught a half-written entry used to
/// take `ps`, the panel and every starting box down with it.
fn register_box(box_dir: &Path, entry: registry::Entry) {
    let text = registry::to_toml(&entry).unwrap_or_else(|e| fail(&e));
    replace_file(&box_dir.join("box.toml"), &text)
        .unwrap_or_else(|e| fail(&format!("cannot write the box registry entry: {e}")));
}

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
/// can be given back. Lists by default — a kept home holds an agent's whole
/// history and an image costs a rebuild, so removing either is something a
/// person asks for rather than something a listing does.
fn gc_cmd(args: &[String]) -> ! {
    let sweep = run::parse_gc_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let items = store_items(&data_home);
    // Partitioned once, so what the report describes and what the loop
    // removes are the same set rather than two answers that have to agree.
    let plan = gc::plan(&items, sweep);
    print!("{}", gc::report(&items, sweep, &plan));
    let refused = if sweep.delete {
        give_back(&plan, true)
    } else {
        0
    };
    std::process::exit(i32::from(refused > 0));
}

/// Everything the data home holds, with what can be proven about each.
///
/// One walk, so `wormhole gc` and the store tab are looking at the same
/// store rather than at two answers that have to agree.
fn store_items(data_home: &Path) -> Vec<gc::Item> {
    let mut items = Vec::new();
    // What the store is keeping something alive for, gathered as the walks
    // go: the digests running boxes are using, and the recipes kept ones
    // start from.
    let mut referenced = BTreeSet::new();
    let mut running = BTreeMap::new();

    // A dead box's directory holds a whole root copy. Walked once and
    // never reaped here: `ps` and the panel reap, and a reap in the middle
    // of a scan renames the very tree this loop has just measured.
    for entry in read_dir(&paths::boxes_dir(data_home)) {
        let path = entry.path();
        let verdict = match box_dir_pid(&path) {
            Some(pid) if alive(pid) => {
                // A running box was copied from its image, and under
                // `rootfs = "readonly"` it *is* the image. Its entry says
                // which, so nothing can delete a box's root in flight.
                if let Some(entry) = running_entry(&path) {
                    referenced.extend(image_digest(&entry));
                    running.insert(entry.key(), pid);
                }
                gc::Verdict::Live(format!("pid {pid} is running"))
            }
            Some(pid) => gc::Verdict::Dead(format!("pid {pid} is gone")),
            None => gc::Verdict::Dead("a reap that never finished".to_owned()),
        };
        items.push(gc::Item {
            bytes: tree_bytes(&path),
            path,
            verdict,
            guard: None,
        });
    }

    // A kept home outlives the workspaces it ran in. What proves it dead is
    // that nothing can start it again, which its record and its recipe say
    // together. Images, bases and artifacts are each named by a digest,
    // and a recipe names every digest the store keeps on its behalf — so
    // the same reads turn "nothing records this" into a proof below. The
    // homes are walked once, each distinct recipe read once.
    let mut keys = BTreeSet::new();
    let mut recipes = BTreeMap::new();
    let mut complete = true;
    for entry in read_dir(&paths::homes_dir(data_home)) {
        let path = entry.path();
        let Some(key) = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let record = read_record(data_home, &key).ok();
        let guard = Some(paths::lock_file(data_home, &key));
        let process = running.get(&key).copied();
        keys.insert(key);
        // A home that could not be read is a recipe that could not be
        // asked, so it counts against completeness like an unreadable one.
        let Some(record) = record else {
            complete = false;
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict: gc::home_verdict(None),
                path,
                guard,
            });
            continue;
        };
        let read = read_recipe(&record, &mut recipes);
        let workspace = record.workspace.display().to_string();
        let verdict = gc::home_verdict(Some(gc::Evidence {
            running: process,
            workspace: &workspace,
            any_workspace_exists: record.workspaces().any(Path::is_dir),
            recipe: gc::recipe(&record, read, Path::is_dir),
        }));
        // A dead box keeps nothing alive. Any other whose recipe could not
        // be read may be the very one that references an image, so the
        // answer says so rather than proving something on a gap in the
        // evidence.
        match read {
            _ if matches!(verdict, gc::Verdict::Dead(_)) => {}
            Some(manifest) => referenced.extend(manifest::referenced_digests(manifest)),
            None => complete = false,
        }
        items.push(gc::Item {
            bytes: tree_bytes(&path),
            verdict,
            path,
            guard,
        });
    }

    // A lock and a record each belong to a home, and the file's stem is
    // exactly the key that home is named by, so the keys just gathered
    // answer this without a stat each.
    type Judge = fn(&str, &BTreeSet<String>) -> gc::Verdict;
    let beside_homes: [(PathBuf, Judge); 2] = [
        (paths::locks_dir(data_home), gc::lock_verdict),
        (paths::records_dir(data_home), gc::kept_verdict),
    ];
    for (dir, verdict) in beside_homes {
        for entry in read_dir(&dir) {
            let path = entry.path();
            let Some(key) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict: verdict(key, &keys),
                path,
                guard: None,
            });
        }
    }

    for (dir, what) in [
        (paths::images_dir(data_home), "image"),
        (paths::bases_dir(data_home), "base"),
        (paths::artifacts_dir(data_home), "artifact"),
    ] {
        for entry in read_dir(&dir) {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            // A tree still being assembled is its builder's, not a digest
            // nobody references.
            let (verdict, guard) = match name.strip_suffix(paths::PARTIAL) {
                Some(digest) => {
                    let claim = paths::build_lock(data_home, digest);
                    (gc::partial_verdict(lock::held(&claim), what), Some(claim))
                }
                None => (gc::built_verdict(name, &referenced, complete, what), None),
            };
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict,
                path,
                guard,
            });
        }
    }

    // Biggest first: what is worth deciding about is what is worth seeing.
    items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
    items
}

/// Removes what a plan has taken, and counts what would not go.
///
/// The loud form when a person asked at a command line: space that did
/// not come back must never be reported as though it had. The panel says
/// the same thing on its own screen, so it asks for the quiet one.
fn give_back(plan: &gc::Plan<'_>, loud: bool) -> usize {
    let mut refused = 0usize;
    for item in &plan.take {
        // Removed only under the claim that guards it: the scan read the
        // store a moment ago, and a box may have started since.
        let removed = match &item.guard {
            None => image::remove(&item.path),
            Some(guard) => lock::try_lock(guard).and_then(|claim| match claim {
                Some(_held) => image::remove(&item.path),
                None => Err(format!("{} is in use; left alone", item.path.display())),
            }),
        };
        match removed {
            Ok(()) if loud => println!("removed {}", item.path.display()),
            Ok(()) => {}
            Err(why) => {
                if loud {
                    eprintln!("wormhole: {why}");
                }
                refused += 1;
            }
        }
    }
    refused
}

/// `x` on the store tab: give back everything this sweep has proven.
fn sweep_store(data_home: &Path, unreferenced: bool) -> Result<(), String> {
    let sweep = gc::Sweep {
        delete: true,
        unreferenced,
    };
    let items = store_items(data_home);
    let plan = gc::plan(&items, sweep);
    match give_back(&plan, false) {
        0 => Ok(()),
        refused => Err(format!(
            "{refused} of {} could not be given back",
            plan.take.len()
        )),
    }
}

/// A running box's entry, as it wrote it at start. `None` when it cannot
/// be read: a box mid-start has not written one yet.
fn running_entry(box_dir: &Path) -> Option<registry::Entry> {
    let text = std::fs::read_to_string(box_dir.join("box.toml")).ok()?;
    registry::parse(&text).ok()
}

fn image_digest(entry: &registry::Entry) -> Option<String> {
    Path::new(&entry.image)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
}

/// A kept box's recipe: its workspace's own manifest, or the role it was
/// made from. `None` when it cannot be read — a role removed, a manifest
/// since made invalid.
///
/// Boxes commonly share a role, so each distinct recipe is read once: a
/// role reads the same wherever its boxes ran, and a workspace's own file
/// is that workspace's.
///
/// Never the launch resolver: that one may fetch a pinned commit and stop
/// for a confirm, and a listing that reaches the network or seizes the
/// terminal is not a listing. Reading is all this needs, so reading is all
/// it is allowed.
fn read_recipe<'a>(
    record: &home::Record,
    read: &'a mut BTreeMap<(Option<String>, Option<PathBuf>), Option<manifest::Manifest>>,
) -> Option<&'a manifest::Manifest> {
    let role = record.role_ref();
    let at = role.is_none().then(|| record.workspace.clone());
    read.entry((role, at))
        .or_insert_with_key(|(role, _)| {
            roles::try_resolve_manifest_in(&record.workspace, role.as_deref(), roles::Fetch::Never)
                .ok()
                .map(|resolved| resolved.manifest)
        })
        .as_ref()
}

/// A directory's entries, or none when it is not there yet. Every gc scan
/// wants the same "absent is empty" reading.
fn read_dir(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).map_or_else(|_| Vec::new(), |read| read.flatten().collect())
}

/// How much disk a tree holds. Apparent size, not blocks: a reflinked copy
/// shares its blocks with the image, so counting blocks would report a box
/// as free when deleting it really does give the space back once the image
/// goes too.
fn tree_bytes(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    read_dir(path)
        .iter()
        .map(|entry| tree_bytes(&entry.path()))
        .sum()
}

/// Lists running boxes and reaps entries whose process is gone — a box
/// that died without cleanup must not haunt the listing forever.
///
/// `--all` lists every box this host keeps, running or idle. An idle box
/// is exactly the thing you resume, so leaving it invisible would make it
/// unreachable in practice however well it was kept. An id or name shows
/// that one box and, while it runs, the environment it runs under.
fn ps(args: &[String]) -> ! {
    let parsed = run::parse_ps_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let scan = box_listings(&data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&scan.problems);
    let now = now_unix();
    match parsed {
        run::PsArgs::All => print_boxes(&scan.boxes, now, home::NO_BOXES_YET),
        run::PsArgs::Running => {
            let running: Vec<home::Listing> = scan
                .boxes
                .into_iter()
                .filter(|listing| listing.running.is_some())
                .collect();
            print_boxes(&running, now, home::NO_BOXES_RUNNING);
        }
        run::PsArgs::One(wanted) => {
            let listing = home::listed(&scan.boxes, &wanted)
                .unwrap_or_else(|| fail(&home::no_box_found(&wanted)));
            print!("{}", home::list(std::slice::from_ref(listing), now));
            // The `+N` on the row, spelled out. A fact reachable only
            // from a panel is a fact no script can have.
            print!(
                "\n{}",
                home::served_block(&home::served(&listing.record, &|path: &Path| path.is_dir()))
            );
            if let Some(pid) = listing.running
                && let Ok(baked) = read_baked_env(&paths::box_dir(&data_home, pid))
            {
                print!("\n{}", boxenv::table(&baked));
            }
        }
    }
    std::process::exit(0);
}

/// The one table, or the caller's own words for an empty one.
fn print_boxes(boxes: &[home::Listing], now_unix: u64, empty: &str) {
    if boxes.is_empty() {
        println!("{empty}");
    } else {
        print!("{}", home::list(boxes, now_unix));
    }
}

/// Now as unix seconds; a clock before 1970 reads as zero rather than a
/// panic.
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Every box whose process still runs, oldest first, reaping the entries
/// of those that died without cleanup along the way.
///
/// A box directory is named by its owning pid, so liveness is decided from
/// the name and the entry is read only for a box that is still there. That
/// order is what lets a dead box be reaped whatever its entry says — even
/// unreadable, even absent because it died mid-start.
///
/// One entry it cannot read is that box's problem and is returned beside
/// the others; a registry it cannot read at all is nobody's box and is an
/// error, because "no boxes running" would then be a lie.
fn live_boxes(data_home: &Path) -> Result<(Vec<registry::Entry>, Vec<String>), String> {
    let boxes = paths::boxes_dir(data_home);
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    let dir = match std::fs::read_dir(&boxes) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((entries, problems)),
        Err(e) => return Err(format!("cannot read {}: {e}", boxes.display())),
    };
    for found in dir.flatten() {
        let path = found.path();
        // Only a directory named by a pid is an entry. `reap` renames a
        // dead box's to `<pid>.dead`, which this skips while it is being
        // deleted — otherwise every scan would reap it again.
        let Some(pid) = box_dir_pid(&path) else {
            // Unless the deletion never finished: the process that started
            // it may have exited first. Any later scan picks it back up,
            // so a whole root copy cannot be orphaned on the disk.
            if path.extension().is_some_and(|ext| ext == DEAD) {
                image::discard_detached(&path);
            }
            continue;
        };
        if !alive(pid) {
            reap(&path);
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path.join("box.toml")) else {
            continue; // a box that has not written its entry yet
        };
        // The entry belongs to another process: one file we cannot read
        // must not take down a listing, a panel tick or a starting box.
        match registry::parse(&text) {
            Ok(entry) => entries.push(entry),
            Err(e) => problems.push(format!("box {pid} has an unreadable entry: {e}")),
        }
    }
    entries.sort_by_key(|entry| entry.started_unix);
    Ok((entries, problems))
}

/// What `reap` renames a dead box's directory to, so no scan mistakes it
/// for an entry.
const DEAD: &str = "dead";

/// The pid a box directory is named by — the box's identity, the same one
/// `attach` and `stop` are given. `paths::box_dir` writes these names; this
/// is the only place that reads one back.
fn box_dir_pid(box_dir: &Path) -> Option<u32> {
    box_dir.file_name()?.to_str()?.parse().ok()
}

fn alive(pid: u32) -> bool {
    PathBuf::from("/proc").join(pid.to_string()).is_dir()
}

/// Removes a dead box's directory without making the caller wait: the
/// dir holds a whole root copy, and `ps`, `box` and the panel all scan
/// here. The O(1) rename makes it invisible at once — the new name is no
/// longer a pid, which is what `live_boxes` scans for — and the real
/// deletion runs detached.
fn reap(box_dir: &Path) {
    let trash = box_dir.with_extension(DEAD);
    if std::fs::rename(box_dir, &trash).is_err() {
        // Another scan got there first, or it is already gone.
        return;
    }
    image::discard_detached(&trash);
}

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
    let shown = match manifest::bound(resolved.manifest, record.agent.as_deref()) {
        Ok(shown) => shown,
        Err(why) => {
            say(&why.to_string());
            return false;
        }
    };
    let image = paths::image_dir(data_home, &manifest::recipe_digest(&shown));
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
        let shown = manifest::bound(resolved.manifest, run.as_deref())
            .unwrap_or_else(|e| fail(&e.to_string()));
        let digest = manifest::recipe_digest(&shown);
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

/// Kills a box's PID 1. Its own `wormhole box` sees the exit and cleans
/// up; a box already going away is not an error.
///
/// Reports rather than swallows. Both callers have somewhere to put a
/// failure — the command on stderr, the panel on its own screen — and a
/// stop that could not happen must never look like one that did.
fn stop_box(data_home: &Path, id: u32) -> Result<(), String> {
    let init = init_pid(data_home, id)?;
    match nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(init as i32),
        nix::sys::signal::Signal::SIGKILL,
    ) {
        // Gone before the signal landed is the outcome that was wanted.
        Ok(()) | Err(nix::errno::Errno::ESRCH) => Ok(()),
        Err(e) => Err(format!("cannot stop the box's init {init}: {e}")),
    }
}

/// `wormhole stop <id>`: end a running box from anywhere.
///
/// A box outlives the terminal that started it, so ending one cannot
/// require sitting in the panel — which is what `d` alone meant. Takes
/// the same id `ps` prints and `attach` accepts.
fn stop_cmd(args: &[String]) -> ! {
    let [id] = args else {
        usage("usage: wormhole stop <id>");
    };
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    stop_box(&data_home, entry.pid).unwrap_or_else(|e| fail(&e));
    println!("stopping box {id}");
    std::process::exit(0);
}

/// The workspace a command was typed in. A box belongs to one tree, and
/// this is what says which tree the person asking is standing in.
fn here() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|e| fail(&format!("cannot read the working directory: {e}")))
}

/// The boxes named on a command line, and what the scan could not read.
///
/// Every name becomes a box before any of them is touched: half a list
/// removed and the rest refused over a typo at the end is the worst
/// outcome a removal can have, and this is what makes it impossible.
///
/// Fallible, because the panel owns its terminal and has a line of its own
/// to say this on. `targets` is the same answer for a command, which has
/// nothing else to do with a refusal.
/// What one lookup found: the boxes asked for, every record it read on the
/// way — the commands that follow need them — and what it could not read.
type Found = (Vec<home::Target>, Vec<home::Record>, Vec<String>);

fn find_targets(data_home: &Path, workspace: &Path, wanted: &[String]) -> Result<Found, String> {
    let kept = kept_boxes(data_home)?;
    let found = wanted
        .iter()
        .map(|name| home::target(&kept.records, &kept.keys, workspace, name))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((found, kept.records, kept.problems))
}

/// The same, for a command: what the scan could not read is said on
/// stderr, and a name nothing answers to ends the process.
///
/// The kept records come back with the targets because the commands that
/// follow need them — renaming asks whether a name is free — and reading
/// every home twice for one command is reading it once too often.
fn targets(data_home: &Path, wanted: &[String]) -> (Vec<home::Target>, Vec<home::Record>) {
    let (found, kept, problems) =
        find_targets(data_home, &here(), wanted).unwrap_or_else(|e| fail(&e));
    // A home we could not read may be the very box being asked for, so
    // the reason is said before the refusal rather than swallowed by it.
    report_problems(&problems);
    (found, kept)
}

/// The one box a command names. [`targets`] for the commands that take
/// several, this for the ones that take exactly one.
fn one_target(data_home: &Path, wanted: &str) -> (home::Target, Vec<home::Record>) {
    let (mut found, kept) = targets(data_home, &[wanted.to_owned()]);
    (found.remove(0), kept)
}

/// A box whose claim this process holds, and the only thing the lifecycle
/// verbs will act on.
///
/// The claim is the only honest answer to "is this box running": reading a
/// list can go stale between the reading and the removal, and taking the
/// lock cannot. Making it the *type* rather than a line at the top of
/// three functions is what stops the fourth verb from forgetting it — a
/// verb that never sees a `Claimed` cannot touch a home an agent is
/// writing to.
struct Claimed<'a> {
    target: &'a home::Target,
    _claim: Flock<std::fs::File>,
}

impl<'a> Claimed<'a> {
    fn take(data_home: &Path, target: &'a home::Target) -> Result<Self, String> {
        let claim =
            lock::try_lock(&paths::lock_file(data_home, &target.key))?.ok_or_else(|| {
                format!(
                    "box {id} is running{held}; `wormhole stop {id}` first",
                    id = target.id,
                    held = lock::holder(data_home, &target.key)
                )
            })?;
        Ok(Claimed {
            target,
            _claim: claim,
        })
    }

    /// Takes the box away: the home it kept.
    ///
    /// The lock file stays. It is the claim being held right now, and
    /// unlinking it would let another start take a second, different lock
    /// on the same box while this one is still deleting. It costs nothing,
    /// it is reused when the ordinal is, and `gc` reclaims the rest.
    fn remove(&self, data_home: &Path) -> Result<(), String> {
        image::remove(&paths::home_dir(data_home, &self.target.key))?;
        image::remove(&paths::record_file(data_home, &self.target.key))
    }

    /// Empties the home and keeps the box's record.
    ///
    /// The box survives: same id, same name, same workspace, same role.
    /// Only what the agent put there is gone — which is the difference
    /// between starting over and starting somewhere else, and the reason
    /// this is not `remove` followed by `box --new`.
    fn reset(&self, data_home: &Path) -> Result<(), String> {
        let home = paths::home_dir(data_home, &self.target.key);
        image::remove(&home)?;
        std::fs::create_dir_all(&home)
            .map_err(|e| format!("cannot create box home {}: {e}", home.display()))?;
        // Written again because an older wormhole's record was in the
        // home just emptied. A box with none is left empty, which is what
        // it already was: the next start writes one.
        self.target
            .record
            .as_ref()
            .map_or(Ok(()), |record| write_box_record(data_home, record))
    }

    /// Sets what the box answers to besides its id.
    ///
    /// Refused while it runs, which the claim has already proved: a
    /// running box's registry entry carries the name it started under,
    /// nothing rewrites that entry in flight, and a rename `attach` could
    /// not follow would be a rename in name only.
    fn rename(&self, data_home: &Path, kept: &[home::Record], alias: &str) -> Result<(), String> {
        // A name lives in the record, so a box with none has nothing to
        // rename — and nothing that says which workspace the name would
        // belong to. Starting it once writes the record this needs.
        let record = self.target.record.as_ref().ok_or_else(|| {
            format!(
                "box {id} has no readable record, so it has nothing to name; \
                 start it once, or `wormhole remove {id}`",
                id = self.target.id
            )
        })?;
        if let Some(taken) = home::alias_conflict(kept, alias, &record.id) {
            return Err(home::alias_taken(alias, &taken.id));
        }
        let renamed = home::Record {
            alias: Some(alias.to_owned()),
            ..record.clone()
        };
        write_box_record(data_home, &renamed)
    }
}

/// Writes a box's record host-side. The one writer, so a start, a reset
/// and a rename cannot disagree about what a record on disk is.
///
/// Atomically, because the panel reads this file once a second while it
/// draws: a reader must never see half of one. Then whatever an older
/// wormhole left in the home goes, so no copy the agent can edit stays
/// behind to be read by one.
fn write_box_record(data_home: &Path, record: &home::Record) -> Result<(), String> {
    replace_file(
        &paths::record_file(data_home, &record.key),
        home::to_toml(record)?,
    )?;
    let home = paths::home_dir(data_home, &record.key);
    if !home.is_dir() {
        return Ok(());
    }
    let kept = Confined::beneath(&home)?;
    [home::LEGACY_RECORD, home::LEGACY_STAMP]
        .iter()
        .try_for_each(|legacy| kept.remove(legacy))
}

/// `wormhole remove <id|name>...`: take boxes away.
///
/// `gc` reclaims what it can *prove* is dead. This removes a box that is
/// merely finished with, which nothing else could ever prove.
fn remove_cmd(args: &[String]) -> ! {
    let parsed = run::parse_remove_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (found, _) = targets(&data_home, &parsed.ids);
    for target in &found {
        let claimed = Claimed::take(&data_home, target).unwrap_or_else(|e| fail(&e));
        claimed.remove(&data_home).unwrap_or_else(|e| fail(&e));
        // The panel's sentence, said here too: one act, one thing it is
        // reported as, whichever surface asked for it.
        println!("{}", tui::Act::Remove(target.id.clone()).done());
    }
    std::process::exit(0);
}

/// `wormhole reset <id|name>`: keep the box, throw away what is in it.
fn reset_cmd(args: &[String]) -> ! {
    let parsed = run::parse_reset_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (target, _) = one_target(&data_home, &parsed.id);
    let claimed = Claimed::take(&data_home, &target).unwrap_or_else(|e| fail(&e));
    claimed.reset(&data_home).unwrap_or_else(|e| fail(&e));
    println!("{}", tui::Act::Reset(target.id).done());
    std::process::exit(0);
}

/// `wormhole rename <id|name> <new name>`: the name you type instead of
/// twelve hex characters, settable without starting the box.
fn rename_cmd(args: &[String]) -> ! {
    let parsed = run::parse_rename_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (target, kept) = one_target(&data_home, &parsed.id);
    let claimed = Claimed::take(&data_home, &target).unwrap_or_else(|e| fail(&e));
    claimed
        .rename(&data_home, &kept, &parsed.alias)
        .unwrap_or_else(|e| fail(&e));
    println!("box {} is now {}", target.id, parsed.alias);
    std::process::exit(0);
}

fn box_alias(
    data_home: &Path,
    box_key: &str,
    box_id: &str,
    wanted: Option<&str>,
) -> Option<String> {
    let Some(wanted) = wanted else {
        // One read of this box's record rather than a scan of every box
        // on the host to look at one field of one of them.
        return read_record(data_home, box_key)
            .ok()
            .and_then(|record| record.alias);
    };
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&kept.problems);
    // The rule and the sentence both live beside `is_usable_alias`, so a
    // start, a rename and the panel give one answer to one question.
    if let Some(taken) = home::alias_conflict(&kept.records, wanted, box_id) {
        fail(&home::alias_taken(wanted, &taken.id));
    }
    Some(wanted.to_owned())
}

/// The running box an id names, or the refusal that says what lists them.
///
/// One reader, so "no box by that id" cannot fork across the commands that
/// ask it — which it already had, with `attach` and `stop` giving two
/// answers to one question.
fn running_box(data_home: &Path, wanted: &str) -> registry::Entry {
    let (live, problems) = live_boxes(data_home).unwrap_or_else(|e| fail(&e));
    // An entry we could not read may be the very box being asked for, so
    // the reason is said before the refusal rather than swallowed by it.
    report_problems(&problems);
    // The same rule a kept box is found by, so `stop api` and
    // `box --id api` can never mean two different boxes.
    live.into_iter()
        .find(|entry| home::answers_to(&entry.box_id, entry.alias.as_deref(), wanted))
        .unwrap_or_else(|| {
            fail(&format!(
                "no box {wanted} is running; `wormhole ps` lists the running ones \
                 and `--all` every kept one"
            ))
        })
}

/// The host pid of a box's PID 1, from the pidfile beside its root copy.
/// One reader, so "what init.pid is" cannot fork; callers pick loud or
/// quiet on the Result.
fn init_pid(data_home: &Path, id: u32) -> Result<u32, String> {
    let file = paths::box_dir(data_home, id).join("init.pid");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read the box's init pid: {e}"))?;
    text.trim()
        .parse()
        .map_err(|_| format!("corrupt init.pid: {text:?}"))
}

/// Joins a running box by its `wormhole ps` id.
fn attach(args: &[String]) -> ! {
    let parsed = run::parse_attach_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    attach_box(&parsed.id, parsed.command, &parsed.env)
}

/// Runs `command` in the running box, on this terminal. The agent stays
/// in the terminal the box was started in.
///
/// Takes the same id everything else does. A box is named one way in this
/// CLI, so what `ps` prints is what `attach` and `--id` accept.
fn attach_box(id: &str, command: Vec<String>, env_args: &[run::EnvArg]) -> ! {
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    // The baked env, refreshed: the attacher's host wins where it is set,
    // the baked value survives where it is not, fixed never moves.
    let host = host_env();
    let box_dir = paths::box_dir(&data_home, entry.pid);
    let baked = read_baked_env(&box_dir).unwrap_or_else(|e| fail(&e));
    let (refreshed, changes) = boxenv::refresh(&baked, env_args, &host);
    refuse_unfilled(env_args, &refreshed);
    if let Some(line) = boxenv::diff_line(&changes) {
        println!("{line}");
    }
    if !changes.is_empty() {
        write_baked_env(&box_dir, &refreshed);
    }
    let env = boxenv::to_env(&refreshed);
    // Attaching brings a second terminal, and it is rarely the one the box
    // was started in. Its description is carried in before the join, or
    // this terminal would be named to the box without being resolvable in
    // it. A terminal the host itself cannot describe is left as it is:
    // there is nothing truer to say about it from here.
    if let Ok(kept) = Confined::beneath(&paths::home_dir(&data_home, &entry.key())) {
        terminfo::carry(&host, &kept);
    }
    let init = init_pid(&data_home, entry.pid).unwrap_or_else(|e| fail(&e));
    boundary::attach(init, &entry.workspace, &command, &env)
}

/// Secrets live in this file, so it is born owner-only.
fn write_baked_env(box_dir: &Path, baked: &boxenv::BakedEnv) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let text = boxenv::to_toml(baked).unwrap_or_else(|e| fail(&e));
    let file = paths::baked_env(box_dir);
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", file.display())));
}

/// A box whose environment cannot be read gets no session: the
/// attacher's own would carry the whole host environment in.
fn read_baked_env(box_dir: &Path) -> Result<boxenv::BakedEnv, String> {
    let file = paths::baked_env(box_dir);
    let text = std::fs::read_to_string(&file).map_err(|e| {
        format!(
            "cannot read the box's environment {}: {e}; stop the box and start it again",
            file.display()
        )
    })?;
    boxenv::parse(&text)
}

/// `wormhole secret list|set|remove`: the host-side store of values a
/// manifest's `ask` fills once. Names print; values never do. `set` reads
/// the value masked from the terminal, or from a piped stdin — never from
/// argv, where it would land in shell history.
fn secret_cmd(args: &[String]) -> ! {
    let strings: Vec<&str> = args.iter().map(String::as_str).collect();
    match strings.as_slice() {
        ["list"] => {
            let store = read_secrets();
            if store.is_empty() {
                println!("no secrets kept");
            }
            for name in store.keys() {
                println!("{name}");
            }
        }
        ["set", name] => {
            use std::io::IsTerminal;
            let value = if std::io::stdin().is_terminal() {
                prompt_secret(name)
                    .unwrap_or_else(|| fail("no terminal to ask on; pipe the value in instead"))
            } else {
                let mut piped = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut piped)
                    .unwrap_or_else(|e| fail(&format!("cannot read the value: {e}")));
                piped.trim_end_matches(['\r', '\n']).to_owned()
            };
            if value.is_empty() {
                fail("an empty value would keep nothing; give one");
            }
            let mut store = read_secrets();
            store.insert((*name).to_owned(), value);
            write_secrets(&store);
            println!("{name} kept for every box");
        }
        ["remove", name] => {
            let mut store = read_secrets();
            if store.remove(*name).is_none() {
                fail(&format!("no secret {name} is kept"));
            }
            write_secrets(&store);
            println!("{name} removed; the next box that asks for it asks you");
        }
        _ => usage("usage: wormhole secret list | set NAME | remove NAME"),
    }
    std::process::exit(0)
}

/// Keeps a value for every box, without exiting. The same store
/// `wormhole secret set` writes, so the panel and the command cannot
/// disagree about what is kept.
fn keep_secret(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("an empty value would keep nothing; give one".to_owned());
    }
    let mut store = read_secrets();
    store.insert(name.to_owned(), value.to_owned());
    write_secrets(&store);
    Ok(())
}

/// Forgets one. The next box whose recipe asks for it asks you again.
fn forget_secret(name: &str) -> Result<(), String> {
    let mut store = read_secrets();
    if store.remove(name).is_none() {
        return Err(format!("no secret {name} is kept"));
    }
    write_secrets(&store);
    Ok(())
}

/// The host-side secret store, absent file meaning empty store.
fn read_secrets() -> wormhole_core::secrets::Store {
    let file = paths::secrets_file(&config_home());
    match std::fs::read_to_string(&file) {
        Ok(text) => wormhole_core::secrets::parse(&text).unwrap_or_else(|e| fail(&e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => fail(&format!("cannot read {}: {e}", file.display())),
    }
}

fn write_secrets(store: &wormhole_core::secrets::Store) {
    let text = wormhole_core::secrets::to_toml(store).unwrap_or_else(|e| fail(&e));
    replace_file_private(&paths::secrets_file(&config_home()), text).unwrap_or_else(|e| fail(&e));
}

/// Asks for every `ask` variable still without a value, once ever: the
/// answer goes to the host-side store, so every later box — any role,
/// any workspace — already has it. Off a terminal nothing can ask, so
/// the start says what would fill the gap and moves on.
fn ask_secrets(
    declared: &BTreeMap<String, manifest::EnvVar>,
    baked: &boxenv::BakedEnv,
    mut store: wormhole_core::secrets::Store,
) -> Option<wormhole_core::secrets::Store> {
    let mut kept = false;
    for name in boxenv::to_ask(declared, baked) {
        let Some(value) = prompt_secret(name) else {
            eprintln!(
                "wormhole: {name} has no value and no terminal to ask on; \
                 run `wormhole secret set {name}`"
            );
            continue;
        };
        if value.is_empty() {
            continue;
        }
        store.insert(name.to_owned(), value);
        kept = true;
    }
    if !kept {
        return None;
    }
    write_secrets(&store);
    println!(
        "kept in {} for every box",
        paths::secrets_file(&config_home()).display()
    );
    Some(store)
}

/// One masked line read from the terminal itself, not stdin: `/dev/tty`
/// is what makes this work under a pipe, and its absence is what makes
/// "no terminal" true. `None` means nobody can answer; an empty answer
/// means "not now" and is the caller's to interpret.
fn prompt_secret(name: &str) -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    let _ = write!(
        tty,
        "{name} (asked once, kept for every box; empty skips): "
    );
    let _ = tty.flush();
    let quiet = nix::sys::termios::tcgetattr(&tty).ok().inspect(|original| {
        let mut masked = original.clone();
        masked.local_flags &= !nix::sys::termios::LocalFlags::ECHO;
        let _ = nix::sys::termios::tcsetattr(&tty, nix::sys::termios::SetArg::TCSANOW, &masked);
    });
    let mut value = String::new();
    let read = BufReader::new(&tty).read_line(&mut value);
    if let Some(original) = quiet {
        let _ = nix::sys::termios::tcsetattr(&tty, nix::sys::termios::SetArg::TCSANOW, &original);
    }
    let _ = writeln!(tty);
    read.ok()?;
    Some(value.trim_end_matches(['\r', '\n']).to_owned())
}

/// A start or attach that would quietly run without something asked for
/// refuses instead, naming the fix.
fn refuse_unfilled(cli: &[run::EnvArg], env: &boxenv::BakedEnv) {
    if let Some(first) = boxenv::unfilled_cli(cli, env).first() {
        fail(&format!(
            "--env {first}: {first} has no value anywhere; export it or spell --env {first}=VALUE"
        ));
    }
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
    /// The one thing a help page must never do: leave a command out.
    ///
    /// Read off the dispatch itself rather than a second list somebody has
    /// to remember to update — that second list is exactly what drifts.
    /// Internal commands (`__boxed` and friends) are not for anybody to
    /// type, so they are not on the page and are skipped here.
    #[test]
    fn every_command_the_dispatch_answers_is_on_the_help_page() {
        let source = include_str!("main.rs");
        let page = wormhole_core::help::page();
        let mut found = 0;
        for arm in source.split("Some(\"").skip(1) {
            let names = arm.split('"').next().expect("a quoted name");
            for name in names.split("\" | \"") {
                if name.starts_with("__") || name.starts_with('-') {
                    continue;
                }
                found += 1;
                assert!(
                    page.contains(name),
                    "`wormhole {name}` is dispatched and is not on the help page"
                );
            }
        }
        // A parser that matched nothing would pass every assertion above.
        assert!(found > 10, "only found {found} commands to check");
    }

    /// The gap this closes: a panel with one key per verb can only have
    /// as many verbs as there are letters, and the rest of the tool stays
    /// on the command line. Read off the dispatch itself, like the help
    /// page is, because a second list is exactly what drifts.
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

        let source = include_str!("main.rs");
        for arm in source.split("Some(\"").skip(1) {
            let names = arm.split('"').next().expect("a quoted name");
            for name in names.split("\" | \"") {
                if name.starts_with("__") || name.starts_with('-') {
                    continue;
                }
                assert!(
                    offered.contains(&format!("wormhole {name}")),
                    "`wormhole {name}` is dispatched and is in no palette entry:\n{offered}"
                );
            }
        }
    }
    /// The default instructions reach every agent in every box, and the
    /// agent has no terminal: a full-screen program it is told to run
    /// never returns and never prints. The tools table used to send it to
    /// `ncdu` and `btop`.
    #[test]
    fn the_tools_table_names_no_program_that_needs_a_person() {
        const INTERACTIVE: [&str; 9] = [
            "btop", "htop", "top", "ncdu", "less", "more", "vim", "nano", "fzf",
        ];
        let mut rows = 0;
        for line in super::DEFAULT_INSTRUCTIONS.lines() {
            let mut cells = line.split('|').skip(1).map(str::trim);
            let (Some(instead), Some(uses)) = (cells.next(), cells.next()) else {
                continue;
            };
            if instead.is_empty() || instead.starts_with("--") || instead == "Instead of" {
                continue;
            }
            rows += 1;
            for program in INTERACTIVE {
                let names_it = uses
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|word| word == program);
                assert!(
                    !names_it,
                    "the tools table sends the agent to `{program}`, which needs a terminal: {line}"
                );
            }
        }
        assert!(rows > 3, "only {rows} table rows were found to check");
    }

    /// And the other way: a page that lists a command the tool does not
    /// answer to sends the reader somewhere that does not exist.
    #[test]
    fn every_command_the_help_page_lists_is_one_the_dispatch_answers() {
        let source = include_str!("main.rs");
        for command in wormhole_core::help::commands() {
            // `role add` and friends are dispatched by their first word,
            // then by their verb inside `role_cmd`.
            let word = command.split_whitespace().next().expect("a word");
            assert!(
                source.contains(&format!("Some(\"{word}\"")),
                "the help page lists `wormhole {command}`, which nothing dispatches"
            );
        }
    }
}
