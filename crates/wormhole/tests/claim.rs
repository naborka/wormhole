//! One claim per box: an `flock` on a host file, so no namespaces are needed.
//! The box is what is claimed, not the workspace: only starting the same box
//! twice is refused.

use std::path::{Path, PathBuf};

use nix::fcntl::Flock;
use wormhole_core::paths;

mod common;
use common::sandbox::{
    Base, REACHED_THE_IMAGE, RUNS_CLAUDE, Sandbox, hold, stderr, stdout, write_manifest,
};

/// A workspace whose manifest nothing can build from: `wormhole box` takes
/// its claim, reaches the image, and stops there.
fn unbuildable() -> Sandbox {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), RUNS_CLAUDE);
    sandbox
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

#[test]
fn a_box_claims_itself_before_it_looks_for_an_image() {
    let sandbox = unbuildable();

    let output = sandbox.wormhole(&["box"]);
    assert!(!output.status.success(), "{output:?}");
    // The start reached the image and left a lock file: the claim was taken.
    assert!(stdout(&output).contains(REACHED_THE_IMAGE), "{output:?}");
    let lock = lock_of(&sandbox, 0);
    assert!(lock.is_file(), "no lock file at {}", lock.display());
}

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

#[test]
fn starting_the_same_box_twice_is_refused_by_the_kernel() {
    let sandbox = unbuildable();
    let id = sandbox.box_id(0);
    // `--id` names a box that is there, never one it makes: the home exists.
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
    assert!(refusal.contains("4242"), "{refusal}");

    drop(held);
}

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
    // Taking the claim writes this run's pid over the dead one's.
    assert_ne!(
        std::fs::read_to_string(&lock).expect("lock file").trim(),
        "4242"
    );
}
