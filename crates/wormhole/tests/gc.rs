//! `wormhole gc` against a synthetic store: what a bare `--delete` takes,
//! what `--unreferenced` adds, and what is never taken. No namespaces: `gc`
//! only reads and writes the host's own data home.

use std::path::PathBuf;

use wormhole_core::paths;

mod common;
use common::sandbox::{
    Base, RUNS_CLAUDE, Sandbox, an_entry, hold, recipe_digest, stdout, write_manifest,
};
use common::{a_record as record, said};

/// An image directory named by `digest` — the shape `gc` has to reason
/// about.
fn put_image(sandbox: &Sandbox, digest: &str) -> PathBuf {
    let dir = paths::image_dir(sandbox.data(), digest);
    std::fs::create_dir_all(&dir).expect("image dir");
    std::fs::write(dir.join("marker"), "a gigabyte, in spirit").expect("image file");
    dir
}

/// A home whose workspace is gone, which a bare `--delete` would take: the
/// home and its key.
fn a_home_gc_would_take(sandbox: &Sandbox) -> (PathBuf, String) {
    let ws = sandbox.dir("gone");
    let id = paths::box_id(&ws, 0);
    let home = sandbox.keep(&record(&ws, &id, None));
    std::fs::remove_dir_all(&ws).expect("workspace gone");
    (home, paths::box_key(&ws, &id))
}

/// A role box whose projects are all gone, of a role any workspace may
/// resume from: its home, and the role's directory.
fn a_shared_box_nowhere(sandbox: &Sandbox) -> (PathBuf, PathBuf) {
    let role = write_manifest(
        &sandbox.path().join("role"),
        &Base::nowhere("role-recipe"),
        &format!("{RUNS_CLAUDE}resume = \"anywhere\"\n"),
    );
    let (_, home) = sandbox.a_role_box(&sandbox.path().join("gone"), &role);
    (home, role)
}

#[test]
fn gc_takes_a_home_nothing_can_start_again() {
    let sandbox = Sandbox::new();
    let (home, _) = a_home_gc_would_take(&sandbox);

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists());
}

#[test]
fn gc_does_not_take_a_home_whose_claim_is_held() {
    let sandbox = Sandbox::new();
    let (home, key) = a_home_gc_would_take(&sandbox);
    let _claim = hold(&paths::lock_file(sandbox.data(), &key));

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(!output.status.success(), "{}", said(&output));
    assert!(home.exists(), "gc took a home somebody holds");
}

#[test]
fn gc_calls_the_home_of_a_running_box_live() {
    let sandbox = Sandbox::new();
    let (home, key) = a_home_gc_would_take(&sandbox);
    let mut entry = an_entry(
        std::process::id(),
        &sandbox.path().join("gone"),
        paths::key_id(&key).expect("an id"),
    );
    entry.key = Some(key);
    sandbox.register(&entry);

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("is running"), "{}", said(&output));
    assert!(home.exists(), "gc took the home of a running box");
}

/// Every project it ran in may be gone; the next one started with its
/// role still resumes it, so nothing proves it unwanted.
#[test]
fn gc_keeps_a_shared_box_whose_workspaces_are_gone() {
    let sandbox = Sandbox::new();
    let (home, _role) = a_shared_box_nowhere(&sandbox);

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(home.exists(), "a box any workspace may resume was taken");
}

/// No start can resolve a role that is gone, and a start from any other
/// role is refused, so the box can never run again.
#[test]
fn gc_takes_a_box_whose_role_is_gone() {
    let sandbox = Sandbox::new();
    let (home, role) = a_shared_box_nowhere(&sandbox);
    std::fs::remove_dir_all(&role).expect("role gone");

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "a box nothing can start was kept");
}

/// A record says what a box is; with its home gone there is no box.
#[test]
fn gc_reclaims_a_record_whose_home_is_gone() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);
    std::fs::remove_dir_all(&home).expect("home gone");
    let orphan = paths::record_file(sandbox.data(), &paths::box_key(sandbox.workspace(), &id));

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!orphan.exists(), "the orphaned record survived");
}

/// `rm` leaves the lock file behind on purpose. `gc` is what reclaims it,
/// and only once the box it claims is provably gone.
#[test]
fn gc_reclaims_a_lock_whose_box_is_gone() {
    let sandbox = Sandbox::new();
    let orphan = paths::lock_file(
        sandbox.data(),
        &paths::box_key(sandbox.workspace(), &sandbox.box_id(0)),
    );
    std::fs::create_dir_all(orphan.parent().expect("locks dir")).expect("locks dir");
    std::fs::write(&orphan, "").expect("lock");

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!orphan.exists(), "the orphaned lock survived");
}

/// A build's claim sits beside the box claims and has no home. Unlinked
/// while held, the next builder locks a new file and two processes write
/// one `.partial`.
#[test]
fn gc_never_takes_a_build_claim() {
    let sandbox = Sandbox::new();
    let lock = paths::build_lock(sandbox.data(), &"c".repeat(64));
    let _held = hold(&lock);

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(lock.exists(), "a held build claim was removed");
}

/// The gap this closes: every version bump left an image behind and
/// nothing could ever prove it was safe to take.
#[test]
fn gc_proves_an_image_no_box_starts_from_is_unreferenced() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), "");
    sandbox.a_box(None);
    let live = put_image(&sandbox, &recipe_digest(sandbox.workspace()));
    let stale = put_image(&sandbox, &"b".repeat(64));

    let looked = sandbox.wormhole(&["gc"]);
    assert!(looked.status.success(), "{}", said(&looked));
    assert!(said(&looked).contains("unreferenced"), "{}", said(&looked));
    assert!(
        said(&looked).contains("--unreferenced"),
        "the report never offered the flag:\n{}",
        said(&looked)
    );

    // A bare `--delete` is the smaller, certain claim: it leaves this.
    let deleted = sandbox.wormhole(&["gc", "--delete"]);
    assert!(deleted.status.success(), "{}", said(&deleted));
    assert!(stale.exists(), "a bare --delete took an unreferenced image");

    let widened = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);
    assert!(widened.status.success(), "{}", said(&widened));
    assert!(!stale.exists(), "--unreferenced left the stale image");
    assert!(live.exists(), "the image a kept box starts from was taken");
}

/// One unreadable recipe may be the very one that references an image, so
/// an incomplete answer proves nothing — and says which it is.
#[test]
fn gc_proves_nothing_while_a_box_recipe_cannot_be_read() {
    let sandbox = Sandbox::new();
    // A workspace that is still there and holds no manifest at all.
    sandbox.a_box(None);
    let image = put_image(&sandbox, &"b".repeat(64));

    let output = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("unproven"), "{}", said(&output));
    assert!(image.exists(), "an image went on a gap in the evidence");
}

/// A running box is copied from its image, and under `rootfs = "readonly"`
/// it *is* the image. Nothing may take it while the box is in flight.
#[test]
fn gc_keeps_the_image_a_running_box_is_using() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), "");
    let image = put_image(&sandbox, &"b".repeat(64));
    let mut entry = an_entry(std::process::id(), sandbox.workspace(), &sandbox.box_id(0));
    entry.image = image.display().to_string();
    entry.agent = Some("claude".to_owned());
    sandbox.register(&entry);

    let output = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(image.exists(), "the image a running box uses was taken");
}

#[test]
fn gc_leaves_a_build_in_progress_and_takes_one_that_died() {
    let sandbox = Sandbox::new();
    let building = "c".repeat(64);
    let died = "d".repeat(64);
    let in_progress = paths::partial(&put_image(&sandbox, &building));
    std::fs::rename(paths::image_dir(sandbox.data(), &building), &in_progress).expect("partial");
    let left_over = paths::partial(&put_image(&sandbox, &died));
    std::fs::rename(paths::image_dir(sandbox.data(), &died), &left_over).expect("partial");
    let _claim = hold(&paths::build_lock(sandbox.data(), &building));

    let output = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(in_progress.exists(), "gc took a build in progress");
    assert!(!left_over.exists(), "gc left a build that died");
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

#[test]
fn gc_keeps_the_checkout_a_role_is_pinned_to_and_offers_the_rest() {
    let sandbox = Sandbox::new();
    let pinned = "a".repeat(40);
    let stale = "b".repeat(40);
    for sha in [&pinned, &stale] {
        let checkout = paths::checkout_dir(sandbox.data(), sha);
        std::fs::create_dir_all(&checkout).expect("checkout");
        std::fs::write(checkout.join("wormhole.toml"), "a role").expect("file");
        std::fs::write(paths::approval_file(sandbox.data(), sha), "approved").expect("approval");
    }
    sandbox.pointer("mine", "https://example.test/you/role", &pinned);

    let looked = sandbox.wormhole(&["gc"]);
    assert!(said(&looked).contains(&stale), "{}", said(&looked));
    let swept = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);

    assert!(swept.status.success(), "{}", said(&swept));
    assert!(paths::checkout_dir(sandbox.data(), &pinned).is_dir());
    assert!(paths::approval_file(sandbox.data(), &pinned).is_file());
    assert!(!paths::checkout_dir(sandbox.data(), &stale).exists());
    assert!(!paths::approval_file(sandbox.data(), &stale).exists());
}
