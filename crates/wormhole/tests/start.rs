//! What a start writes on the host and decides before any namespace:
//! seeding the kept home, a hostile one included, the record it keeps, and
//! which box it is. These run anywhere; where only the host is read, the
//! box's own exit status is ignored.

use std::path::Path;

use wormhole_core::paths;

mod common;
use common::said;
use common::sandbox::{
    Base, REACHED_THE_IMAGE, RUNS_CLAUDE, Sandbox, stderr, stdout, write_manifest,
};

/// A workspace whose image is built, so a start gets as far as seeding.
/// `agent` is the body of `[agent]`.
fn built(agent: &str) -> Sandbox {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        &format!("[agent]\n{agent}"),
    );
    assert!(sandbox.build().status.success());
    sandbox
}

/// Adds to the workspace's manifest and builds what it now names.
fn rebuilt_with(sandbox: &Sandbox, more: &str) {
    let manifest = sandbox.workspace().join("wormhole.toml");
    let mut text = std::fs::read_to_string(&manifest).expect("manifest");
    text.push_str(more);
    std::fs::write(&manifest, text).expect("manifest");
    assert!(sandbox.build().status.success());
}

fn plant(link: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(link);
    let _ = std::fs::remove_file(link);
    std::os::unix::fs::symlink(to, link).expect("planted");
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

#[test]
fn a_directory_link_in_the_home_does_not_lead_a_start_onto_the_host() {
    let sandbox = built("run = \"claude\"\npreflight = \"hook.sh\"\n");
    std::fs::write(sandbox.workspace().join("hook.sh"), "echo planted\n").expect("hook");
    sandbox.start(&[]);
    let outside = sandbox.dir("outside");
    std::fs::create_dir(outside.join("workspace")).expect("a host directory");
    plant(&sandbox.kept_home().join(".wormhole"), &outside);

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("leads out of"),
        "{}",
        stderr(&refused)
    );
    assert!(
        !outside.join("preflight").exists(),
        "hook written on the host"
    );
    assert!(outside.join("workspace").is_dir(), "host directory removed");
}

#[test]
fn a_file_link_in_the_home_is_replaced_and_its_target_left_alone() {
    let sandbox = built("run = \"claude\"\n");
    sandbox.start(&[]);
    let victim = sandbox.dir("outside").join("bashrc");
    std::fs::write(&victim, "mine\n").expect("victim");
    plant(&sandbox.kept_home().join("AGENTS.md"), &victim);

    sandbox.start(&[]);

    assert_eq!(std::fs::read_to_string(&victim).expect("there"), "mine\n");
    assert!(!sandbox.kept_home().join("AGENTS.md").is_symlink());
}

#[test]
fn a_config_link_does_not_pull_a_host_file_into_the_home() {
    let sandbox = built("run = \"claude\"\n");
    sandbox.start(&[]);
    let secret = sandbox.dir("outside").join("secret.json");
    std::fs::write(&secret, "{\"token\": \"host-only\"}\n").expect("secret");
    plant(&sandbox.kept_home().join(".claude.json"), &secret);

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("leads out of"),
        "{}",
        stderr(&refused)
    );
    assert!(sandbox.kept_home().join(".claude.json").is_symlink());
}

#[test]
fn a_manifest_cannot_name_a_host_file_as_its_instructions() {
    let sandbox = built("run = \"claude\"\n");
    let secret = sandbox.dir("outside").join("id_rsa");
    std::fs::write(&secret, "host-only\n").expect("secret");
    let manifest = sandbox.workspace().join("wormhole.toml");
    let text = std::fs::read_to_string(&manifest).expect("manifest");

    for named in [secret.display().to_string(), "ROLE.md".to_owned()] {
        plant(&sandbox.workspace().join("ROLE.md"), &secret);
        std::fs::write(
            &manifest,
            text.replace(
                "[agent]\n",
                &format!("[agent]\ninstructions = \"{named}\"\n"),
            ),
        )
        .expect("manifest");

        let refused = sandbox.start(&[]);

        assert!(
            stderr(&refused).contains("leads out of"),
            "{named}: {}",
            stderr(&refused)
        );
    }
    let seeded = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md")).unwrap_or_default();
    assert!(!seeded.contains("host-only"), "{seeded}");
}

#[test]
fn a_copy_after_a_share_brings_the_login_and_not_an_empty_file() {
    let sandbox = built("run = \"claude\"\n");
    let login = sandbox.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "{\"login\": true}\n").expect("host login");
    sandbox.start(&["--credentials", "share"]);

    sandbox.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(sandbox.kept_home().join(".claude/.credentials.json"))
            .expect("there"),
        "{\"login\": true}\n"
    );
}

#[test]
fn a_copy_keeps_the_login_the_box_already_has() {
    let sandbox = built("run = \"claude\"\n");
    let login = sandbox.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "host\n").expect("host login");
    sandbox.start(&["--credentials", "copy"]);
    std::fs::write(
        sandbox.kept_home().join(".claude/.credentials.json"),
        "box\n",
    )
    .expect("refreshed");

    sandbox.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(sandbox.kept_home().join(".claude/.credentials.json"))
            .expect("there"),
        "box\n"
    );
}

#[test]
fn a_limit_on_a_host_with_nothing_to_make_a_scope_is_refused_by_name() {
    let sandbox = built("run = \"claude\"\n");
    // Read-only, so the start copies no root and needs no tool on PATH.
    rebuilt_with(
        &sandbox,
        "[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"64M\"\n",
    );

    let refused = sandbox
        .command(&["box", "--", "/bin/true"])
        .env("PATH", sandbox.path().join("no-tools-here"))
        .output()
        .expect("wormhole binary should spawn");

    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("[limits] needs `systemd-run`"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_limit_that_cannot_be_read_is_refused_before_anything_runs() {
    let sandbox = built("run = \"claude\"\n");
    rebuilt_with(
        &sandbox,
        "[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"lots\"\n",
    );

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("[limits] memory wants a size"),
        "{}",
        stderr(&refused)
    );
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

/// The two things `--as` promises and nothing tested: a bare `wormhole
/// box` never drops the name a box already had, and one name never
/// reaches two boxes in a workspace.
#[test]
fn a_name_is_kept_across_starts_and_never_taken_twice() {
    let sandbox = Sandbox::new();
    let mut kept = common::a_record(sandbox.workspace(), "0123456789ab", None);
    kept.name = None;
    kept.agent = None;
    sandbox.keep(&kept);
    // A recipe the start can resolve; the name is settled before anything
    // is built, so its base never has to exist.
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), "");

    // A second box here, under the same name, is refused by name.
    let mut other = common::a_record(sandbox.workspace(), "aabbccddeeff", Some("api"));
    other.name = None;
    other.agent = None;
    other.started_unix = 3;
    sandbox.keep(&other);

    let refused = sandbox.wormhole(&["box", "--id", "0123456789ab", "--as", "api"]);
    let said = stderr(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(said.contains("already names box"), "{said}");
    assert!(said.contains("aabbccddeeff"), "{said}");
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

#[test]
fn a_start_that_fails_leaves_a_box_the_next_start_resumes() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), RUNS_CLAUDE);

    let first = sandbox.start(&[]);
    assert!(!first.status.success(), "the base cannot be fetched");
    let kept = sandbox.homes();
    assert_eq!(kept.len(), 1, "{kept:?}");
    sandbox.record_of(&kept[0]);

    let second = sandbox.start(&[]);
    assert!(said(&second).contains("(resumed)"), "{}", said(&second));
    assert_eq!(sandbox.homes(), kept, "a retry made another box");
    let store = sandbox.wormhole(&["gc"]);
    assert!(!said(&store).contains("unproven"), "{}", said(&store));
}

/// Its recipe is that workspace's own file, which no other start reads.
#[test]
fn a_box_made_from_a_workspace_manifest_is_refused_by_name_elsewhere() {
    let sandbox = Sandbox::new();
    let unbuildable = Base::nowhere("here");
    write_manifest(sandbox.workspace(), &unbuildable, RUNS_CLAUDE);
    let first = write_manifest(&sandbox.path().join("a"), &unbuildable, RUNS_CLAUDE);
    let id = paths::box_id(&first, 0);
    sandbox.keep(&common::a_record(&first, &id, None));

    let output = sandbox.wormhole(&["box", "--id", &id]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("runs only there"), "{refusal}");
    assert!(!stdout(&output).contains(REACHED_THE_IMAGE), "{output:?}");
}

/// A workspace's own manifest has no other workspace for its box to
/// follow you to, and a cloned repository must not widen its own box.
#[test]
fn a_workspace_manifest_cannot_resume_anywhere() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &Base::nowhere("here"),
        &format!("{RUNS_CLAUDE}resume = \"anywhere\"\n"),
    );

    let output = sandbox.wormhole(&["box"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("resume"), "{refusal}");
}

/// A box that does not exist is a typo, not an invitation to make one:
/// a mistyped id must never quietly become a stray box with an empty home.
#[test]
fn naming_a_box_that_does_not_exist_is_refused() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), RUNS_CLAUDE);

    let output = sandbox.wormhole(&["box", "--id", "0123456789ab"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("no box 0123456789ab"), "{refusal}");
}
