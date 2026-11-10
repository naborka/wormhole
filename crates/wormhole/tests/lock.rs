//! One claim per box, held by the kernel. No namespaces involved — the
//! claim is an `flock` on a host file, so this runs anywhere.
//!
//! A workspace is not what is claimed. It holds as many boxes as you make;
//! only starting the *same* box twice is refused.

use std::path::{Path, PathBuf};

use nix::fcntl::Flock;
use wormhole_core::paths;

mod common;
use common::sandbox::{Base, RUNS_CLAUDE, Sandbox, hold, stderr, stdout, write_manifest};

/// What a box says when it has got past the claim and reached the image.
const REACHED_THE_IMAGE: &str = "no image for this manifest yet";

/// A sandbox whose workspace has a manifest nothing can build from:
/// `wormhole box` gets as far as the claim, starts the build a missing
/// image means, and stops there.
fn unbuildable() -> Sandbox {
    let sandbox = Sandbox::new();
    a_workspace_manifest(sandbox.workspace());
    sandbox
}

fn a_workspace_manifest(dir: &Path) {
    write_manifest(dir, &Base::nowhere("here"), RUNS_CLAUDE);
}

/// A role kept in a directory beside the workspace. `resume` is a whole
/// `[agent]` line, or nothing.
fn a_role(sandbox: &Sandbox, name: &str, resume: &str) -> PathBuf {
    write_manifest(
        &sandbox.path().join(name),
        &Base::nowhere("role-recipe"),
        &format!("{RUNS_CLAUDE}{resume}"),
    )
}

/// The whole want: one home, its login and its setup, for every project a
/// role is started in.
#[test]
fn a_role_that_resumes_anywhere_resumes_its_box_in_a_new_workspace() {
    let sandbox = Sandbox::new();
    let role = a_role(&sandbox, "role", "resume = \"anywhere\"\n");
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--role", role.to_str().expect("utf-8")]);
    let stdout = stdout(&output);
    assert!(
        stdout.contains(&format!(
            "box: {id} (resumed; last used in {})",
            first.display()
        )),
        "{output:?}"
    );
}

/// Not saying keeps every existing role's answer: a box per workspace.
#[test]
fn a_role_that_resumes_here_makes_a_new_box_in_a_new_workspace() {
    let sandbox = Sandbox::new();
    let role = a_role(&sandbox, "role", "");
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--role", role.to_str().expect("utf-8")]);
    let stdout = stdout(&output);
    assert!(stdout.contains("(new)"), "{output:?}");
    assert!(!stdout.contains(&id), "{output:?}");
}

/// The bug this pins: `--id` read the recipe of the directory it was typed
/// in and wrote that over the record, so a role box forgot its role.
#[test]
fn naming_a_role_box_from_another_workspace_starts_it_with_its_own_role() {
    let sandbox = unbuildable();
    let role = a_role(&sandbox, "role", "");
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--id", &id]);
    let said = common::said(&output);
    assert!(said.contains("role-recipe"), "{said}");
    assert!(!said.contains("nothing/here"), "{said}");
    assert!(!said.contains("belongs to"), "{said}");
}

/// Its recipe is that workspace's own file, which no other start reads.
#[test]
fn a_box_made_from_a_workspace_manifest_is_refused_by_name_elsewhere() {
    let sandbox = unbuildable();
    let first = sandbox.dir("a");
    a_workspace_manifest(&first);
    let id = paths::box_id(&first, 0);
    sandbox.keep(&common::a_record(&first, &id, None));

    let output = sandbox.wormhole(&["box", "--id", &id]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("runs only there"), "{refusal}");
    assert!(!stdout(&output).contains(REACHED_THE_IMAGE), "{output:?}");
}

/// A box is made from one role for its whole life; naming it with another
/// is a refusal, never a quiet change of what its home holds.
#[test]
fn naming_a_box_with_another_role_is_refused() {
    let sandbox = Sandbox::new();
    let alphaca = a_role(&sandbox, "alphaca", "");
    let java = a_role(&sandbox, "java", "");
    let (id, _) = sandbox.a_role_box(sandbox.workspace(), &alphaca);

    let output = sandbox.wormhole(&["box", "--id", &id, "--role", java.to_str().expect("utf-8")]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(
        refusal.contains(&wormhole_core::source::dir_source(&alphaca)),
        "{refusal}"
    );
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

/// The lock file of the nth box in the workspace.
fn lock_of(sandbox: &Sandbox, ordinal: u32) -> PathBuf {
    paths::lock_file(
        sandbox.data(),
        &paths::box_key(sandbox.workspace(), &sandbox.box_id(ordinal)),
    )
}

/// Takes a box's claim the way a running box holds it, and stamps the file
/// with a pid so a refusal has someone to name.
fn held_by_4242(lock: &Path) -> Flock<std::fs::File> {
    std::fs::create_dir_all(lock.parent().expect("parent")).expect("lock dir");
    std::fs::write(lock, "4242").expect("holder pid");
    hold(lock)
}

/// The claim is what `box` does first: nothing about the workspace or the
/// kept home is touched before it, so a refusal costs nothing.
#[test]
fn a_box_claims_itself_before_it_looks_for_an_image() {
    let sandbox = unbuildable();

    let output = sandbox.wormhole(&["box"]);
    assert!(!output.status.success(), "{output:?}");
    // It got past the claim and reached the image, which is the ordering:
    // the lock is taken, then the work begins.
    assert!(stdout(&output).contains(REACHED_THE_IMAGE), "{output:?}");
    let lock = lock_of(&sandbox, 0);
    assert!(lock.is_file(), "no lock file at {}", lock.display());
}

/// The limit that is gone: a busy box no longer holds the folder. A second
/// `wormhole box` there is a second box, with its own claim and its own
/// kept home.
#[test]
fn a_busy_box_does_not_hold_the_workspace_against_another_one() {
    let sandbox = unbuildable();
    let held = held_by_4242(&lock_of(&sandbox, 0));

    let output = sandbox.wormhole(&["box"]);
    let stderr = stderr(&output);
    let stdout = stdout(&output);
    assert!(!stderr.contains("already running"), "{stderr}");
    assert!(stdout.contains(REACHED_THE_IMAGE), "{stdout}");
    assert!(
        stdout.contains(&format!("box: {} (new)", sandbox.box_id(1))),
        "{stdout}"
    );
    let second = lock_of(&sandbox, 1);
    assert!(second.is_file(), "no second claim at {}", second.display());

    drop(held);
}

/// What is still refused, and all that is: starting the *same* box twice.
/// Two processes in one home would write one history, one config and one
/// instructions file at the same time.
#[test]
fn starting_the_same_box_twice_is_refused_by_the_kernel() {
    let sandbox = unbuildable();
    let id = sandbox.box_id(0);
    // The box exists: `--id` names one that is there, never one it makes.
    std::fs::create_dir_all(paths::home_dir(
        sandbox.data(),
        &paths::box_key(sandbox.workspace(), &id),
    ))
    .expect("box home");
    let held = held_by_4242(&lock_of(&sandbox, 0));

    let output = sandbox.wormhole(&["box", "--id", &id]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("already running"), "{refusal}");
    // The refusal names who holds it, out of the locked file's content.
    assert!(refusal.contains("4242"), "{refusal}");

    drop(held);
}

/// A box that does not exist is a typo, not an invitation to make one:
/// a mistyped id must never quietly become a stray box with an empty home.
#[test]
fn naming_a_box_that_does_not_exist_is_refused() {
    let sandbox = unbuildable();

    let output = sandbox.wormhole(&["box", "--id", "0123456789ab"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("no box 0123456789ab"), "{refusal}");
}

/// What a registry scan could never give: the claim ends with the process,
/// however it ends. A lock file left behind by a box that was killed is
/// not a claim, and the next box takes it without anyone reaping anything.
#[test]
fn a_lock_left_by_a_dead_box_does_not_hold_it() {
    let sandbox = unbuildable();
    let lock = lock_of(&sandbox, 0);
    std::fs::create_dir_all(lock.parent().expect("parent")).expect("lock dir");
    std::fs::write(&lock, "4242").expect("a dead box's pid");

    let output = sandbox.wormhole(&["box"]);
    let stderr = stderr(&output);
    assert!(!stderr.contains("already running"), "{stderr}");
    assert!(stdout(&output).contains(REACHED_THE_IMAGE), "{output:?}");
    // It took the claim, so the file now names this run, not the dead one.
    assert_ne!(
        std::fs::read_to_string(&lock).expect("lock file").trim(),
        "4242"
    );
}
