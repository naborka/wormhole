//! Starting a box: `init`, `build` and `box`. Resolves the recipe, claims
//! the box, makes its image and its home, and hands the plan to the
//! boundary.

use std::path::{Path, PathBuf};

use nix::fcntl::Flock;

use crate::MANIFEST;
use crate::STARTER;
use crate::TOOL_FAILED;
use crate::WORKSPACE_LABEL;
use crate::confined::Confined;
use crate::fail;
use crate::records::{
    kept_boxes, read_record, register_box, report_problems, write_baked_env, write_record,
};
use crate::secrets::{ask_secrets, read_secrets};
use crate::{
    boundary, data_home, here, host_env, image, lock, now_unix, panel, roles, seed, terminfo, usage,
};
use wormhole_core::{
    boxenv, help, home, launch, manifest, paths, product, recipe, registry, run, spec, tui,
};

/// Builds the image this workspace's manifest describes, or reports that
/// it is already built. Two caches: the fetched rootfs under its tarball
/// digest, the installed image under its recipe digest.
pub(crate) fn build(args: &[String]) -> ! {
    let role = match args {
        [] => None,
        [flag, role] if flag == "--role" => Some(role.as_str()),
        _ => usage(&help::usage("build")),
    };
    let resolved = roles::resolve_manifest(role);
    let image = ensure_image(&resolved.manifest, &data_home());
    println!("image ready: {}", image.display());
    std::process::exit(0);
}

/// `wormhole init`: put a working manifest in this workspace.
///
/// The wall used to be here rather than anywhere interesting — a person
/// had to source a rootfs URL and its sixty-four hex characters before
/// anything at all would run.
pub(crate) fn init_cmd(args: &[String]) -> ! {
    if !args.is_empty() {
        usage(&help::usage("init"));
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
    let preview = roles::preview_of(Path::new("."), WORKSPACE_LABEL).unwrap_or_else(|e| fail(&e));
    print!("{preview}");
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
    let recipe = recipe::digest(&manifest.image);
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

    if let Some(script) = recipe::build_script(&manifest.image) {
        println!("installing into {}", partial.display());
        let ca = seed::host_ca(manifest)
            .unwrap_or_else(|e| fail(&e))
            .inspect(|bundle| {
                println!("the build trusts host CA bundle {bundle}");
            });
        if let Err(e) = boundary::build(&partial, &script, manifest.access.dns, &artifacts, ca) {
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
        fail(&product::need_run(names));
    }
    match panel::choose_from(tui::RUN_HEADING, names).unwrap_or_else(|e| fail(&e)) {
        Some(index) => names[index].clone(),
        None => fail(&product::need_run(names)),
    }
}

/// Runs this workspace's agent in a fresh copy of its image. The copy is
/// thrown away afterwards, so nothing the agent does can reach the image
/// the next box starts from. Any command after `--` replaces the agent.
pub(crate) fn run_box(args: &[String]) -> ! {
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
    let roles::Resolved {
        manifest,
        dir: manifest_dir,
        role,
    } = roles::resolve_manifest(role.as_deref());
    let (role_source, role_typed) = match role {
        Some(role) => (Some(role.source), Some(role.typed)),
        None => (None, None),
    };
    if let Some(refusal) =
        named_record.and_then(|record| home::refused_as(record, role_source.as_deref()))
    {
        fail(&refusal);
    }
    // A box made from a workspace's own file runs only in that workspace,
    // and a cloned repository must not decide how far its box reaches.
    if role_source.is_none() && manifest.agent.resume == manifest::Resume::Anywhere {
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
    let mut product = if unbound {
        None
    } else {
        product::bind(&manifest, requested.as_deref()).unwrap_or_else(|e| fail(&e.to_string()))
    };
    if let Some(refusal) =
        product::mismatch(recorded.as_deref(), product.map(|product| product.name))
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
                run: product.map(|product| product.name),
            },
            manifest.agent.resume,
        )
    });
    if unbound {
        requested = read_record(&data_home, &box_key)
            .ok()
            .and_then(|record| record.agent)
            .or_else(|| tui::pick_run(&manifest).map(pick_product));
        product =
            product::bind(&manifest, requested.as_deref()).unwrap_or_else(|e| fail(&e.to_string()));
    }

    // What this box answers to besides its id. `--as` renames it; without
    // one the box keeps the name it already had. Settled before anything
    // is built, because one name on two boxes would make `attach` guess.
    let box_alias = box_alias(&data_home, &box_key, &box_id, parsed.alias.as_deref());

    // Before the home and the image: a login this start cannot deliver is
    // not something to find out after a build.
    let credentials = parsed.credentials.unwrap_or(manifest.access.credentials);
    if let Some(refusal) = product.and_then(|product| product.credentials_refusal(credentials)) {
        fail(&refusal);
    }

    // The record before the home: a start that fails further down must
    // leave a box that can be listed and resumed, never a home nothing
    // can name.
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
            agent: product.map(|product| product.name.to_owned()),
            created_unix: now,
            started_unix: now,
        },
    );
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
    let declared = manifest::declarations(&manifest, product);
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
        None => {
            product::launch_command(&manifest, product).unwrap_or_else(|e| fail(&e.to_string()))
        }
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
            agent: product.map(|product| product.name.to_owned()),
            name: manifest.name.clone(),
            alias: box_alias.clone(),
            started_unix: now_unix(),
        },
    );

    let source = Confined::beneath(&manifest_dir).unwrap_or_else(|e| fail(&e));
    let shared_credentials = seed::home(
        &kept,
        &seed::Seeds {
            manifest: &manifest,
            product,
            source: &source,
            workspace: &workspace,
            credentials,
        },
    )
    .unwrap_or_else(|e| fail(&e));
    // A read-only root is the image itself, shared by every box using it;
    // read-only is what makes that safe.
    let root = match manifest.runtime.rootfs {
        run::RootMode::Readonly => image.clone(),
        run::RootMode::Copy => box_dir.join("root"),
    };
    let start = spec::Start {
        image: root.clone(),
        root: manifest.runtime.rootfs,
        home,
        workspace,
        grants: manifest
            .access
            .grants
            .iter()
            .map(|g| seed::expand_home(g))
            .collect::<Result<_, _>>()
            .unwrap_or_else(|e| fail(&e)),
        shared_credentials,
        ca: seed::host_ca(&manifest)
            .unwrap_or_else(|e| fail(&e))
            .inspect(|bundle| println!("trusting host CA bundle {bundle}")),
        dns: manifest.access.dns,
        env: boxenv::to_env(&baked),
        command,
        pidfile: box_dir.join("init.pid"),
    };
    // Planned before the root is copied: a start the plan refuses has
    // cost nothing yet.
    let planned = boundary::plan(&start).unwrap_or_else(|e| fail(&e));
    if manifest.runtime.rootfs == run::RootMode::Copy {
        image::copy(&image, &root).unwrap_or_else(|e| fail(&e));
    }
    // What the box was handed beyond the baseline, as the last line before
    // the agent takes the terminal.
    if let Some(banner) = launch::banner(&start) {
        println!("{banner}");
    }
    write_baked_env(&box_dir, &baked);
    let code = boundary::run(&planned, &manifest.limits).unwrap_or_else(|e| {
        eprintln!("wormhole: {e}");
        TOOL_FAILED
    });
    image::discard(&box_dir);
    std::process::exit(code);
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

/// A start or attach that would quietly run without something asked for
/// refuses instead, naming the fix.
pub(crate) fn refuse_unfilled(cli: &[run::EnvArg], env: &boxenv::BakedEnv) {
    if let Some(first) = boxenv::unfilled_cli(cli, env).first() {
        fail(&format!(
            "--env {first}: {first} has no value anywhere; export it or spell --env {first}=VALUE"
        ));
    }
}
