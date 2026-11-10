//! `wormhole build` end to end against a `file://` tarball, so it needs no
//! network and no namespaces.

use std::path::Path;

use wormhole_core::paths;

mod common;
use common::sandbox::{
    Base, RUNS_CLAUDE, Sandbox, hold, recipe_digest, stderr, stdout, write_manifest,
};
use common::{one_image, rootfs_tarball, said};

/// Writes a file and returns the path a `file://` URL names it by.
fn a_file_holding(dir: &Path, name: &str, content: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("artifact written");
    path.display().to_string()
}

#[test]
fn build_fetches_verifies_and_extracts_the_rootfs() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(sandbox.workspace(), &base, "");

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    let stdout = stdout(&output);
    assert!(
        stdout.contains("fetching file://"),
        "the build must say what it fetches:\n{stdout}"
    );

    let unpacked = sandbox.data().join("wormhole/bases").join(base.sha256());
    assert_eq!(
        std::fs::read_to_string(unpacked.join("bin/hello")).expect("extracted file"),
        "#!/bin/sh\necho hi\n"
    );
    assert!(
        !unpacked.join("rootfs.tar").exists(),
        "tarball was left behind"
    );
    assert!(
        one_image(sandbox.data()).join("bin/hello").exists(),
        "image has no rootfs"
    );
}

/// A box with no image is not a refusal. The image is what a box is made
/// of, and making it is wormhole's work, not a step the user has to
/// remember before every first start.
///
/// The box itself needs namespaces this host may not have, so its exit
/// status is ignored on purpose; the image is on the host either way.
#[test]
fn a_box_with_no_image_builds_one_instead_of_refusing() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");

    let output = sandbox.start(&[]);

    let stdout = stdout(&output);
    assert!(
        stdout.contains("no image for this manifest yet"),
        "{stdout}"
    );
    assert!(
        one_image(sandbox.data()).join("bin/hello").exists(),
        "the box refused instead of building:\n{}",
        stderr(&output)
    );
}

/// Two wormholes wanting one image is ordinary now that a box builds its
/// own. They assemble the same `<digest>.partial` directory, so the second
/// must wait for the first rather than write into its work.
#[test]
fn a_second_build_waits_for_the_one_already_running() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    let recipe = recipe_digest(sandbox.workspace());
    let held = hold(&paths::build_lock(sandbox.data(), &recipe));

    let mut child = sandbox
        .command(&["build"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("wormhole binary should spawn");

    // Blocks until it says it is waiting, so nothing here depends on how
    // long the second build takes to reach the claim. The read ends when
    // the child exits, so a build that never waits fails rather than hangs.
    let mut reader = std::io::BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut line = String::new();
    let mut waited = false;
    while std::io::BufRead::read_line(&mut reader, &mut line).unwrap_or(0) > 0 {
        if line.contains("waiting") {
            waited = true;
            break;
        }
        line.clear();
    }
    assert!(waited, "the second build did not wait for the first");
    assert!(
        !sandbox
            .data()
            .join("wormhole/images")
            .join(&recipe)
            .is_dir(),
        "the second build finished while the first held the claim"
    );

    drop(held);
    // Drained, and only then waited for: the pipe stays open to the end,
    // so the freed build is never killed by writing into a closed one.
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut reader, &mut rest).expect("the rest of the build");
    assert!(child.wait().expect("child").success(), "{rest}");
    assert!(one_image(sandbox.data()).join("bin/hello").exists());
}

#[test]
fn a_second_build_reuses_the_image() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(sandbox.workspace(), &base, "");

    assert!(sandbox.build().status.success());
    let marker = sandbox
        .data()
        .join("wormhole/bases")
        .join(base.sha256())
        .join("reused-proof");
    std::fs::write(&marker, "kept").expect("marker written");

    assert!(sandbox.build().status.success());
    assert!(marker.exists(), "the image was rebuilt instead of reused");
}

#[test]
fn a_wrong_digest_refuses_and_leaves_no_image() {
    let sandbox = Sandbox::new();
    let (tarball, _) = rootfs_tarball(sandbox.path());
    let wrong = "0".repeat(64);
    write_manifest(sandbox.workspace(), &Base::file(&tarball, &wrong), "");

    let output = sandbox.build();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("digest does not match"),
        "{}",
        stderr(&output)
    );
    assert!(!sandbox.data().join("wormhole/bases").join(&wrong).is_dir());
}

/// A cached artifact is disk like any other cache — one of this repo's own
/// is 100 MB — so `gc` has to be able to name it. It is reported and never
/// removed, for the same reason a base is: nothing records which recipe
/// still wants it.
#[test]
fn gc_names_a_cached_artifact_it_cannot_prove_unwanted() {
    let sandbox = Sandbox::new();
    let digest = "a".repeat(64);
    let cached = sandbox.data().join("wormhole/artifacts").join(&digest);
    std::fs::create_dir_all(cached.parent().expect("a directory")).expect("cache dir");
    std::fs::write(&cached, "some fetched bytes").expect("cached artifact");

    let output = sandbox.wormhole(&["gc"]);
    let stdout = stdout(&output);
    assert!(stdout.contains(&digest), "{stdout}");
    assert!(cached.is_file(), "gc removed what it cannot prove unwanted");
}

/// An artifact is proved by its digest exactly as the base is, and on the
/// host, before any box starts. Bytes that do not match are not the bytes
/// the recipe named, so there is nothing to build from.
#[test]
fn a_wrong_artifact_digest_refuses_and_leaves_no_image() {
    let sandbox = Sandbox::new();
    let artifact = a_file_holding(sandbox.path(), "tool", "the real bytes");
    let wrong = "0".repeat(64);
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        &format!(
            "build = [\"true\"]\n[[image.artifact]]\nurl = \"file://{artifact}\"\nsha256 = \"{wrong}\"\ninto = \"/tmp/tool\"\n"
        ),
    );

    let output = sandbox.build();
    assert!(!output.status.success());
    let stderr = stderr(&output);
    assert!(stderr.contains("digest does not match"), "{stderr}");
    assert!(!sandbox.data().join("wormhole/images").is_dir(), "{stderr}");
}

/// `wormhole box` prepares the workspace's kept home — the directory and
/// the agent's instructions file — before it enters any namespace, so
/// this holds even where `unshare` is denied and the box itself cannot
/// start. The box's exit status is ignored on purpose.
#[test]
fn box_seeds_the_kept_home_with_the_instructions() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\ninstructions = \"ROLE.md\"\n",
    );
    std::fs::write(sandbox.workspace().join("ROLE.md"), "Be the architect.\n")
        .expect("role written");
    assert!(sandbox.build().status.success());

    sandbox.start(&[]);

    let home = sandbox.kept_home();
    assert!(
        home.file_name()
            .expect("name")
            .to_string_lossy()
            .starts_with("workspace-"),
        "home named after the workspace: {}",
        home.display()
    );
    let text = std::fs::read_to_string(home.join("AGENTS.md")).expect("instructions seeded");
    let default = text.find("isolated box").expect("built-in instructions");
    let extra = text.find("Be the architect.").expect("extra instructions");
    assert!(default < extra, "extra instructions must come last");
    // The agent's own file is a pointer, so the text exists exactly once.
    let pointer = std::fs::read_to_string(home.join(".claude/CLAUDE.md")).expect("pointer seeded");
    assert_eq!(pointer, "@~/AGENTS.md\n");

    let config = std::fs::read_to_string(home.join(".claude.json")).expect("config seeded");
    for answered in [
        "\"hasCompletedOnboarding\": true",
        "\"bypassPermissionsModeAccepted\": true",
        "\"hasTrustDialogAccepted\": true",
    ] {
        assert!(config.contains(answered), "{answered} missing:\n{config}");
    }
    assert!(
        config.contains(&format!("\"{}\"", sandbox.workspace().display())),
        "trust must name the workspace:\n{config}"
    );
    let settings =
        std::fs::read_to_string(home.join(".claude/settings.json")).expect("settings seeded");
    for answered in [
        "\"skipDangerousModePermissionPrompt\": true",
        "\"defaultMode\": \"bypassPermissions\"",
    ] {
        assert!(
            settings.contains(answered),
            "{answered} missing:\n{settings}"
        );
    }
}

/// A workspace holds as many boxes as you make, each with its own kept
/// home — and a bare `wormhole box` goes back to one instead of piling up
/// a stranger every time.
///
/// The box itself needs namespaces this may not have; the homes are
/// prepared before any of that, so the exit status is ignored on purpose.
#[test]
fn a_workspace_holds_as_many_boxes_as_you_make() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    assert!(sandbox.build().status.success());

    let first = stdout(&sandbox.start(&[]));
    let second = stdout(&sandbox.start(&["--new"]));
    assert!(first.contains("(new)"), "{first}");
    assert!(second.contains("(new)"), "{second}");

    let homes = sandbox.homes();
    assert_eq!(homes.len(), 2, "{homes:?}");
    let ids: std::collections::BTreeSet<String> = homes
        .iter()
        .map(|home| sandbox.record_of(home).id)
        .collect();
    assert_eq!(ids.len(), 2, "two boxes must not share an id: {ids:?}");

    // A third bare run is not a third box: it goes back to one of these.
    let third = stdout(&sandbox.start(&[]));
    assert!(third.contains("(resumed)"), "{third}");
    assert_eq!(sandbox.homes().len(), 2);
    assert!(
        ids.iter().any(|id| third.contains(id.as_str())),
        "resumed a box that is not one of {ids:?}: {third}"
    );
}

/// What a start is told lands where it means it: the name after `--as`
/// is the name the box answers to, and where its role comes from is what
/// the next start matches on. Every earlier test wrote records by hand, so
/// a start that filed the two the wrong way round passed all of them.
#[test]
fn a_start_records_its_name_and_its_role_where_each_belongs() {
    let sandbox = Sandbox::new();
    let role = write_manifest(&sandbox.path().join("roles/tester"), &sandbox.rootfs(), "");
    let role_arg = role.display().to_string();
    let run = |args: &[&str]| said(&sandbox.wormhole(args));

    let first = run(&[
        "box",
        "--role",
        &role_arg,
        "--new",
        "--as",
        "api",
        "--",
        "/bin/true",
    ]);
    let record = sandbox.record_of(&sandbox.kept_home());
    assert_eq!(record.alias.as_deref(), Some("api"), "{first}");
    assert_eq!(
        record.source,
        Some(wormhole_core::source::dir_source(&role)),
        "{first}"
    );

    assert!(run(&["ps", "--all"]).contains("api"));
    let again = run(&["box", "--role", &role_arg, "--", "/bin/true"]);
    assert!(
        again.contains(&format!("box: {} (resumed)", record.id)),
        "{again}"
    );
    let named = run(&["box", "--id", "api", "--role", &role_arg, "--", "/bin/true"]);
    assert!(!named.contains("no box api"), "{named}");
}

/// A home kept before boxes had ids must be picked up as its workspace's
/// first box. Orphaning it would throw away the agent's whole history and
/// everything the preflight hook installed, for a change that renames
/// nothing on disk.
#[test]
fn a_home_from_before_box_ids_is_resumed_not_orphaned() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    assert!(sandbox.build().status.success());

    // A home exactly as an older wormhole left it: named by a digest of
    // the workspace, stamped with that path and nothing else.
    let id = sandbox.box_id(0);
    let legacy = sandbox
        .data()
        .join("wormhole/homes")
        .join(format!("workspace-{id}"));
    std::fs::create_dir_all(legacy.join(".wormhole")).expect("legacy home");
    std::fs::write(
        legacy.join(".wormhole/workspace"),
        format!("{}\n", sandbox.workspace().display()),
    )
    .expect("legacy stamp");
    std::fs::write(legacy.join("history"), "what the agent remembers").expect("kept state");

    let stdout = stdout(&sandbox.start(&[]));

    assert!(stdout.contains(&format!("box: {id} (resumed)")), "{stdout}");
    assert_eq!(
        std::fs::read_to_string(legacy.join("history")).expect("kept state survived"),
        "what the agent remembers"
    );
    // Resumed, so no second home was made beside it.
    assert_eq!(sandbox.homes().len(), 1);
    // And its full record is now the host's, out of the agent's reach, so
    // the next start needs no guessing and no trust in the home.
    assert_eq!(sandbox.record_of(&legacy).id, id);
    assert!(!legacy.join(".wormhole/workspace").exists());
    assert!(!legacy.join(".wormhole/box.toml").exists());
}

/// A record an older wormhole left in the home is read once, then moved
/// out. Left there, the agent could rewrite which workspace or role the
/// next start trusts it for.
#[test]
fn a_record_left_in_the_home_moves_host_side_at_the_next_start() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    let id = sandbox.box_id(0);
    let mut record = common::a_record(sandbox.workspace(), &id, Some("api"));
    record.agent = None;
    let home = paths::home_dir(sandbox.data(), &record.key);
    std::fs::create_dir_all(home.join(".wormhole")).expect("home");
    std::fs::write(
        home.join(wormhole_core::home::LEGACY_RECORD),
        wormhole_core::home::to_toml(&record).expect("toml"),
    )
    .expect("legacy record");

    let said = said(&sandbox.start(&["--id", "api"]));

    let moved = sandbox.record_of(&home);
    assert_eq!(moved.id, id, "{said}");
    assert_eq!(moved.alias.as_deref(), Some("api"), "{said}");
    assert!(
        !home.join(wormhole_core::home::LEGACY_RECORD).exists(),
        "the agent can still rewrite its record:\n{said}"
    );
}

/// A `wormhole ps --all` that could not see an idle box would make it
/// unreachable however well it was kept.
#[test]
fn an_idle_box_is_listed_so_it_can_be_resumed() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    assert!(sandbox.build().status.success());
    sandbox.start(&[]);

    let all = stdout(&sandbox.wormhole(&["ps", "--all"]));
    assert!(all.contains(&sandbox.box_id(0)), "{all}");
    assert!(all.contains("idle"), "{all}");
    // Running boxes only, by default: nothing is running here.
    let running = stdout(&sandbox.wormhole(&["ps"]));
    assert!(running.contains("no boxes running"), "{running}");
}

/// A role is a manifest plus instructions kept in the user's config; it
/// serves workspaces that carry no `wormhole.toml` of their own.
#[test]
fn a_role_serves_a_workspace_without_a_manifest() {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\ninstructions = \"ROLE.md\"\n",
    );
    std::fs::write(role.join("ROLE.md"), "You test things.\n").expect("role instructions");

    let build = sandbox.wormhole(&["build", "--role", "tester"]);
    assert!(build.status.success(), "{}", stderr(&build));

    sandbox.start(&["--role", "tester"]);
    let text = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md"))
        .expect("instructions seeded");
    assert!(text.contains("You test things."), "{text}");
}

/// `--role` is the user speaking; the workspace file is a default. The
/// explicit word wins, or a workspace with its own manifest could never
/// try another role.
#[test]
fn an_explicit_role_beats_the_workspace_manifest() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(
        sandbox.workspace(),
        &base,
        "[agent]\nrun = \"claude\"\ninstructions = \"WS.md\"\n",
    );
    std::fs::write(sandbox.workspace().join("WS.md"), "From the workspace.\n")
        .expect("ws instructions");
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &base,
        "[agent]\nrun = \"claude\"\ninstructions = \"ROLE.md\"\n",
    );
    std::fs::write(role.join("ROLE.md"), "From the role.\n").expect("role instructions");
    assert!(sandbox.build().status.success());

    let output = sandbox.start(&["--role", "tester"]);
    assert!(
        stdout(&output).contains("manifest: role tester"),
        "the box must say which manifest it uses:\n{}",
        stdout(&output)
    );
    let text = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md"))
        .expect("instructions seeded");
    assert!(text.contains("From the role."), "{text}");
    assert!(!text.contains("From the workspace."), "{text}");
}

/// The hook is role data like the instructions: seeded into the kept home
/// where the box can run it, freshly on every start.
#[test]
fn box_seeds_the_preflight_hook_into_the_kept_home() {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\npreflight = \"hooks/preflight.sh\"\n",
    );
    std::fs::create_dir_all(role.join("hooks")).expect("hooks dir");
    std::fs::write(role.join("hooks/preflight.sh"), "echo ready\n").expect("hook written");

    assert!(
        sandbox
            .wormhole(&["build", "--role", "tester"])
            .status
            .success()
    );
    sandbox.start(&["--role", "tester"]);

    assert_eq!(
        std::fs::read_to_string(sandbox.kept_home().join(".wormhole/preflight"))
            .expect("hook seeded"),
        "echo ready\n"
    );
}

/// A manifest that names a hook it does not carry must stop the launch on
/// the host, not leave the box to die on a file that is not there.
#[test]
fn a_missing_preflight_script_is_refused_before_the_box_starts() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\npreflight = \"hooks/preflight.sh\"\n",
    );
    assert!(sandbox.build().status.success());

    let output = sandbox.start(&[]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("hooks/preflight.sh"),
        "{}",
        stderr(&output)
    );
}

/// Rule files are role data like the hook: every file of the named
/// directory lands in `rules/` at the box home, fresh on every start, so
/// a file the role dropped does not survive in the box.
#[test]
fn box_seeds_the_rules_dir_into_the_kept_home_freshly() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &base,
        "[agent]\nrun = \"claude\"\nrules = \"rules\"\n",
    );
    std::fs::create_dir_all(role.join("rules")).expect("rules dir");
    std::fs::write(role.join("rules/rust.md"), "Rust rules.\n").expect("rule written");
    std::fs::write(role.join("rules/old.md"), "Dropped later.\n").expect("rule written");

    assert!(
        sandbox
            .wormhole(&["build", "--role", "tester"])
            .status
            .success()
    );
    sandbox.start(&["--role", "tester"]);
    let seeded = sandbox.kept_home().join("rules");
    assert_eq!(
        std::fs::read_to_string(seeded.join("rust.md")).expect("rule seeded"),
        "Rust rules.\n"
    );
    assert!(seeded.join("old.md").is_file());

    std::fs::remove_file(role.join("rules/old.md")).expect("rule dropped");
    sandbox.start(&["--role", "tester"]);
    assert!(seeded.join("rust.md").is_file());
    assert!(!seeded.join("old.md").exists(), "a dropped rule survived");

    write_manifest(&role, &base, RUNS_CLAUDE);
    sandbox.start(&["--role", "tester"]);
    assert!(
        !seeded.exists(),
        "rules survived the manifest dropping them"
    );
}

/// A manifest that names a rules directory the role does not carry stops
/// the launch on the host, with the path in the error.
#[test]
fn a_missing_rules_dir_is_refused_before_the_box_starts() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\nrules = \"rules\"\n",
    );
    assert!(sandbox.build().status.success());

    let output = sandbox.start(&[]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("rules"), "{}", stderr(&output));
}

/// A role argument with a path separator is the role's directory itself —
/// no install into the config dir needed to try one out.
#[test]
fn a_role_can_be_named_by_its_path() {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.path().join("elsewhere/tester"),
        &sandbox.rootfs(),
        "",
    );

    for named_as in [role.display().to_string(), "../elsewhere/tester".to_owned()] {
        let output = sandbox.wormhole(&["build", "--role", &named_as]);
        assert!(
            output.status.success(),
            "--role {named_as}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn a_missing_manifest_says_so() {
    let sandbox = Sandbox::new();
    let output = sandbox.build();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("wormhole.toml"),
        "{}",
        stderr(&output)
    );
}
