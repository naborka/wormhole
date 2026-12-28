//! Starting a box: `init`, `build` and `box`. Resolves the recipe, claims
//! the box, makes its image and its home, and hands the plan to the
//! boundary.

use std::path::{Path, PathBuf};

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
    boundary, data_home, here, host_env, image, lock, now_unix, panel, roles, seed, ssh_agent,
    terminfo, usage,
};
use wormhole_core::{
    boxenv, help, home, launch, manifest, paths, product, recipe, registry, run, spec, tui,
};

pub(crate) fn build(args: &[String]) -> ! {
    let role = match args {
        [] => None,
        [flag, role] if flag == "--role" => Some(role.as_str()),
        _ => usage(&help::usage("build")),
    };
    let resolved = roles::resolve_manifest(role);
    let data_home = data_home();
    let manifest = &resolved.manifest;
    let image_path = paths::image_dir(&data_home, &recipe::digest(&manifest.image));
    let ssh_hosts = manifest
        .access
        .ssh
        .as_ref()
        .map_or(&[][..], |ssh| ssh.hosts.as_slice());
    resolved
        .approval
        .ask(
            &data_home,
            &roles::PreviewInput {
                manifest,
                files: &resolved.files,
                label: resolved.approval.label(),
                image_ready: image_path.is_dir(),
                credentials: manifest.access.credentials,
                ssh_hosts,
                ssh_key: manifest
                    .access
                    .ssh
                    .as_ref()
                    .and_then(|ssh| ssh.key.as_deref()),
                env_extra: &[],
                command: None,
            },
        )
        .unwrap_or_else(|e| fail(&e));
    let image = ensure_image(manifest, &data_home);
    println!("image ready: {}", image.display());
    std::process::exit(0);
}

pub(crate) fn init_cmd(args: &[String]) -> ! {
    if !args.is_empty() {
        usage(&help::usage("init"));
    }
    let path = PathBuf::from(MANIFEST);
    // Never over an existing one: it is somebody's recipe and there is no
    // undo.
    if path.exists() {
        fail(&format!(
            "this workspace already has a {MANIFEST}; \
             `wormhole box` starts a box from it"
        ));
    }
    std::fs::write(&path, STARTER)
        .unwrap_or_else(|e| fail(&format!("cannot write {MANIFEST}: {e}")));
    // Whoever ran `init` asked for exactly this recipe.
    let written = std::env::current_dir()
        .unwrap_or_else(|e| fail(&format!("cannot resolve this folder: {e}")))
        .join(MANIFEST);
    let approval = paths::recipe_approval(&data_home(), &written, STARTER);
    crate::replace_file(&approval, MANIFEST).unwrap_or_else(|e| fail(&e));
    // The starter runs shell on this machine when the image is built, so
    // its preview is printed here, not left for somebody to find.
    let preview = roles::preview(STARTER, WORKSPACE_LABEL).unwrap_or_else(|e| fail(&e));
    print!("{preview}");
    println!("wrote {MANIFEST}; `wormhole box` starts a box from it");
    std::process::exit(0);
}

/// The build is claimed by the digest of what is built, and waited for,
/// never refused: two starts wanting one image would both write one
/// `.partial` directory.
fn ensure_image(manifest: &manifest::Manifest, data_home: &Path) -> PathBuf {
    let recipe = recipe::digest(&manifest.image);
    let image = paths::image_dir(data_home, &recipe);
    if image.is_dir() {
        return image;
    }
    let _claim = claim_build(data_home, &recipe, "this image");
    // Asked again: the wait for the claim may have been for this very image.
    if image.is_dir() {
        return image;
    }

    println!("no image for this manifest yet; building it");
    // The base is shared by every manifest naming the same tarball, so it
    // is claimed by its own digest, not by this recipe's.
    let base = {
        let _claim = claim_build(data_home, &manifest.image.base_sha256, "this rootfs");
        image::ensure_base(manifest, data_home).unwrap_or_else(|e| fail(&e))
    };
    // Before the copy: a recipe naming bytes that are missing or wrong
    // leaves nothing behind.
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
        if let Err(e) = boundary::build(
            &partial,
            &script,
            manifest.access.dns,
            manifest.access.network,
            &artifacts,
            ca,
        ) {
            image::discard(&partial);
            fail(&e);
        }
    }
    image::finish(&partial, &image).unwrap_or_else(|e| fail(&e))
}

/// Every artifact the recipe names, fetched on the host and proved, as
/// `(host file, path in the box)`.
fn fetch_artifacts(manifest: &manifest::Manifest, data_home: &Path) -> Vec<(String, String)> {
    manifest
        .image
        .artifacts
        .iter()
        .map(|artifact| {
            // Claimed by the artifact's digest: two builds fetching one
            // file would both write one `.partial` and neither would match.
            let file = {
                let _claim = claim_build(data_home, &artifact.sha256, "this artifact");
                image::ensure_artifact(&artifact.url, &artifact.sha256, data_home)
                    .unwrap_or_else(|e| fail(&e))
            };
            (file.display().to_string(), artifact.into.clone())
        })
        .collect()
}

/// Waits for whoever is building what `digest` names. Held until the
/// returned lock is dropped.
pub(crate) fn claim_build(data_home: &Path, digest: &str, what: &str) -> lock::BuildClaim {
    let file = paths::build_lock(data_home, digest);
    lock::wait_for_build(&file, &format!("another wormhole is building {what}"))
        .unwrap_or_else(|e| fail(&e))
}

fn pick_product(names: &[String]) -> String {
    if !roles::someone_is_present() {
        fail(&product::need_run(names));
    }
    match panel::choose_from(tui::RUN_HEADING, names).unwrap_or_else(|e| fail(&e)) {
        Some(index) => names[index].clone(),
        None => fail(&product::need_run(names)),
    }
}

/// A command after `--` runs in place of the product.
pub(crate) fn run_box(args: &[String]) -> ! {
    let parsed = run::parse_box_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();

    let workspace = here();

    // A box named by `--id` is claimed before anything is resolved:
    // resolving a role can fetch over the network and stop to ask, and
    // `box X is already running` must cost nothing.
    let named = parsed
        .id
        .as_deref()
        .map(|id| lock::claim_named(&data_home, &workspace, id));
    let named_record = named
        .as_ref()
        .and_then(|claim| claim.target.record.as_ref());

    // A named box starts from the role it was made from, never from what
    // this directory holds.
    if let Some(refusal) =
        named_record.and_then(|record| home::refused_elsewhere(record, &workspace))
    {
        fail(&refusal);
    }
    let role = parsed
        .role
        .clone()
        .or_else(|| named_record.and_then(home::Record::role_ref));

    // Resolved before the search for a box to resume: `--role alphaca` and
    // `--role ./roles/alphaca` name one role, and only resolving says so.
    let roles::Resolved {
        manifest,
        role,
        approval,
        files,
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
    // A cloned repository must not decide how far its box reaches.
    if role_source.is_none() && manifest.agent.resume == manifest::Resume::Anywhere {
        fail(&format!(
            "this workspace's {MANIFEST} says resume = \"anywhere\", but a box made \
             from a workspace's own {MANIFEST} runs only there; that line belongs in a role"
        ));
    }

    // A box named by `--id` runs its recorded product. A `--run` that
    // disagrees is refused, never a silent switch of the home's product.
    let recorded = named_record.and_then(|record| record.agent.clone());
    let mut requested = parsed.run.clone().or(recorded.clone());
    // A new box has no recorded product to resume, so one is asked for
    // before the box exists.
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

    // The claim is held until this process exits: `exit` runs no
    // destructor, so the kernel releases it.
    let lock::Claim {
        target:
            home::Target {
                id: box_id,
                key: box_key,
                record: existing_record,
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

    // Settled before anything is built: one alias on two boxes would make
    // `attach` guess.
    let box_alias = box_alias(&data_home, &box_key, &box_id, parsed.alias.as_deref());

    // Before the home and the image: a login this start cannot deliver
    // must not be found out after a build.
    let credentials = parsed.credentials.unwrap_or(manifest.access.credentials);
    if let Some(refusal) = product.and_then(|product| product.credentials_refusal(credentials)) {
        fail(&refusal);
    }

    let ssh_store = ssh_agent::try_read_store().unwrap_or_else(|e| fail(&e));
    let box_ssh_hosts = existing_record
        .as_ref()
        .and_then(|record| record.ssh_hosts.clone());
    let (manifest_ssh_hosts, manifest_ssh_key) = match &manifest.access.ssh {
        Some(ssh) => (ssh.hosts.as_slice(), ssh.key.as_deref()),
        None => (&[][..], None),
    };
    let effective_ssh = wormhole_core::ssh::effective_hosts(
        box_ssh_hosts.as_deref(),
        &ssh_store.defaults,
        manifest_ssh_hosts,
    );
    let env_extra: Vec<String> = parsed.env.iter().map(|arg| arg.name.clone()).collect();
    let image_ready = paths::image_dir(&data_home, &recipe::digest(&manifest.image)).is_dir();
    if let Err(why) = approval.ask(
        &data_home,
        &roles::PreviewInput {
            manifest: &manifest,
            files: &files,
            label: approval.label(),
            image_ready,
            credentials,
            ssh_hosts: &effective_ssh,
            ssh_key: manifest_ssh_key,
            env_extra: &env_extra,
            command: parsed.command.as_deref(),
        },
    ) {
        let _ = lock::unlink_held(&_claim, &paths::lock_file(&data_home, &box_key));
        fail(&why);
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
            ssh_hosts: None,
            created_unix: now,
            started_unix: now,
        },
    );
    let home = paths::home_dir(&data_home, &box_key);
    std::fs::create_dir_all(&home)
        .unwrap_or_else(|e| fail(&format!("cannot create box home {}: {e}", home.display())));
    // The environment is settled, and refused, before the image is built.
    // `carried` writes the terminal's description into the home, so it
    // runs after the home exists.
    let kept = Confined::beneath(&home).unwrap_or_else(|e| fail(&e));
    let host = terminfo::carried(host_env(), &kept);
    let declared = manifest::declarations(&manifest, product);
    let store = read_secrets();
    let mut baked = boxenv::resolve(&declared, &parsed.env, &host, &store);
    // An answer lands in the store and the store is resolved again: the
    // resolution rule has one body, in `boxenv::resolve`.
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

    // Named by this process's pid, so two boxes never share a root copy.
    // Registered before the multi-second root copy, so `ps` lists the box
    // and `gc` counts its image as in use while it starts.
    let box_dir = paths::box_dir(&data_home, std::process::id());
    // One left under this pid is a dead box's: this process has the pid now.
    if box_dir.exists() {
        crate::records::reap(&box_dir);
    }
    std::fs::create_dir_all(&box_dir)
        .unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", box_dir.display())));
    // Held until this process ends, so running is never judged by a pid.
    let _running = lock::try_lock(&paths::box_lock(&box_dir))
        .unwrap_or_else(|e| fail(&e))
        .unwrap_or_else(|| fail("another process holds this box's directory"));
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

    let shared_credentials = seed::home(
        &kept,
        &seed::Seeds {
            manifest: &manifest,
            product,
            files: &files,
            workspace: &workspace,
            credentials,
        },
    )
    .unwrap_or_else(|e| fail(&e));
    // Held, like the claim, until this process exits, and the agent with it.
    let mut agent = ssh_agent::start_for_box(
        &effective_ssh,
        manifest_ssh_key,
        &box_dir,
        roles::someone_is_present(),
    )
    .unwrap_or_else(|e| fail(&e));
    if !effective_ssh.is_empty() && !baked.contains_key(wormhole_core::ssh::AUTH_SOCK) {
        baked.insert(
            wormhole_core::ssh::AUTH_SOCK.to_owned(),
            boxenv::Var {
                value: wormhole_core::ssh::AGENT_IN_BOX.to_owned(),
                source: boxenv::Source::Fixed,
                secret: false,
            },
        );
    }
    let env = boxenv::to_env(&baked);
    // A read-only root is the image itself, shared by every box using it.
    let root = match manifest.runtime.rootfs {
        run::RootMode::Readonly => image.clone(),
        run::RootMode::Copy => box_dir.join("root"),
    };
    let start = spec::Start {
        image: root.clone(),
        root: manifest.runtime.rootfs,
        home,
        workspace,
        grants: expand_homes(&manifest.access.grants),
        writable: expand_homes(&manifest.access.writable),
        network: manifest.access.network,
        shared_credentials,
        ca: seed::host_ca(&manifest)
            .unwrap_or_else(|e| fail(&e))
            .inspect(|bundle| println!("trusting host CA bundle {bundle}")),
        ssh: Some(agent.lent.clone()),
        dns: manifest.access.dns,
        env,
        command,
        pidfile: box_dir.join("init.pid"),
    };
    // Planned before the root is copied: a start the plan refuses has
    // cost nothing yet.
    let planned = boundary::plan(&start).unwrap_or_else(|e| fail(&e));
    if manifest.runtime.rootfs == run::RootMode::Copy {
        image::copy(&image, &root).unwrap_or_else(|e| fail(&e));
    }
    if let Some(banner) = launch::banner(&start) {
        println!("{banner}");
    }
    write_baked_env(&box_dir, &baked);
    let code = boundary::run(
        &planned,
        &manifest.limits,
        &paths::box_ctl(&box_dir),
        &mut agent,
    )
    .unwrap_or_else(|e| {
        eprintln!("wormhole: {e}");
        TOOL_FAILED
    });
    image::discard(&box_dir);
    std::process::exit(code);
}

/// `~` in a manifest path is the host's home.
fn expand_homes(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|path| seed::expand_home(path))
        .collect::<Result<_, _>>()
        .unwrap_or_else(|e| fail(&e))
}

fn box_alias(
    data_home: &Path,
    box_key: &str,
    box_id: &str,
    wanted: Option<&str>,
) -> Option<String> {
    let Some(wanted) = wanted else {
        // One read of this box's record, not a scan of every box.
        return read_record(data_home, box_key)
            .ok()
            .and_then(|record| record.alias);
    };
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&kept.problems);
    if let Some(taken) = home::alias_conflict(&kept.records, wanted, box_id) {
        fail(&home::alias_taken(wanted, &taken.id));
    }
    Some(wanted.to_owned())
}

pub(crate) fn refuse_unfilled(cli: &[run::EnvArg], env: &boxenv::BakedEnv) {
    if let Some(first) = boxenv::unfilled_cli(cli, env).first() {
        fail(&format!(
            "--env {first}: {first} has no value anywhere; export it or spell --env {first}=VALUE"
        ));
    }
}
