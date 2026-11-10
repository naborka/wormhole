//! One claim per box, held by the kernel. No namespaces involved — the
//! claim is an `flock` on a host file, so this runs anywhere.
//!
//! A workspace is not what is claimed. It holds as many boxes as you make;
//! only starting the *same* box twice is refused.

use std::path::{Path, PathBuf};

use nix::fcntl::Flock;
use wormhole_core::paths;

mod common;
use common::sandbox::{
    Base, REACHED_THE_IMAGE, RUNS_CLAUDE, Sandbox, hold, stderr, stdout, write_manifest,
};

/// A sandbox whose workspace has a manifest nothing can build from:
/// `wormhole box` gets as far as the claim, starts the build a missing
/// image means, and stops there.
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
