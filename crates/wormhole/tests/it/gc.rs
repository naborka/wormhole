//! `wormhole gc` against a synthetic store: what a bare `--delete` takes,
//! what `--unreferenced` adds, and what is never taken. No namespaces: `gc`
//! only reads and writes the host's own data home.

use std::path::PathBuf;

use wormhole_core::paths;

use crate::common::sandbox::{
    Base, RUNS_CLAUDE, Sandbox, an_entry, hold, recipe_digest, write_manifest,
};
use crate::common::{a_record as record, said};

/// An image directory named by `digest`.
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

/// A box whose workspaces are all gone, of a role that resumes anywhere: its
/// home, and the role's directory. `name` tells two of them apart.
fn a_shared_box_nowhere(sandbox: &Sandbox, name: &str) -> (PathBuf, PathBuf) {
    let role = write_manifest(
        &sandbox.path().join(format!("role-{name}")),
        &Base::nowhere("role-recipe"),
        &format!("{RUNS_CLAUDE}resume = \"anywhere\"\n"),
    );
    let (_, home) = sandbox.a_role_box(&sandbox.path().join(format!("gone-{name}")), &role);
    (home, role)
}

#[test]
fn gc_takes_a_home_nothing_can_start_again_with_its_record_and_claim() {
    let sandbox = Sandbox::new();
    let (home, key) = a_home_gc_would_take(&sandbox);
    let lock = paths::lock_file(sandbox.data(), &key);
    drop(hold(&lock));

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists());
    assert!(
        !paths::record_file(sandbox.data(), &key).exists(),
        "the record waited for another sweep"
    );
    assert!(!lock.exists(), "the claim waited for another sweep");
}

/// A size is what removing the thing gives back: a gigabyte of hole is
/// nothing on disk.
#[test]
fn gc_sizes_a_home_by_what_it_holds_on_disk() {
    let sandbox = Sandbox::new();
    let (home, _) = a_home_gc_would_take(&sandbox);
    let file = std::fs::File::create(home.join("sparse")).expect("file");
    file.set_len(1 << 30).expect("a gigabyte of hole");

    let output = sandbox.wormhole(&["gc"]);

    assert!(output.status.success(), "{}", said(&output));
    let row = said(&output)
        .lines()
        .find(|line| line.ends_with(&home.display().to_string()))
        .map(str::to_owned)
        .expect("a row for the home");
    assert!(!row.contains("GiB") && !row.contains("MiB"), "{row}");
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

#[test]
fn a_shared_box_with_no_workspace_lives_as_long_as_its_role() {
    let sandbox = Sandbox::new();
    let (kept, _) = a_shared_box_nowhere(&sandbox, "kept");
    let (orphaned, role) = a_shared_box_nowhere(&sandbox, "orphaned");
    std::fs::remove_dir_all(&role).expect("role gone");

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(kept.exists(), "a box any workspace may resume was taken");
    assert!(!orphaned.exists(), "a box nothing can start was kept");
}

#[test]
fn gc_reclaims_the_record_and_the_lock_of_a_box_whose_home_is_gone() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);
    std::fs::remove_dir_all(&home).expect("home gone");
    let key = paths::box_key(sandbox.workspace(), &id);
    let record = paths::record_file(sandbox.data(), &key);
    let lock = paths::lock_file(sandbox.data(), &key);
    std::fs::create_dir_all(lock.parent().expect("locks dir")).expect("locks dir");
    std::fs::write(&lock, "").expect("lock");

    let output = sandbox.wormhole(&["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!record.exists(), "the orphaned record survived");
    assert!(!lock.exists(), "the orphaned lock survived");
}

/// A build's claim sits beside the box claims and has no home. A role's
/// checkout is claimed by its commit, an image by its digest.
#[test]
fn gc_never_takes_a_build_claim_while_it_is_held() {
    let sandbox = Sandbox::new();
    for named in ["c".repeat(64), "c".repeat(40)] {
        let lock = paths::build_lock(sandbox.data(), &named);
        let _held = hold(&lock);

        let output = sandbox.wormhole(&["gc", "--delete"]);

        assert!(output.status.success(), "{}", said(&output));
        assert!(lock.exists(), "a held build claim was removed");
    }
}

/// A build removes its claim when it ends; one left is a build that died.
#[test]
fn gc_takes_a_build_claim_nobody_holds() {
    let sandbox = Sandbox::new();
    let lock = paths::build_lock(sandbox.data(), &"c".repeat(64));
    drop(hold(&lock));

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(!lock.exists(), "a claim nobody holds was kept");
}

/// The box is gone, but a start may be claiming it again right now.
#[test]
fn gc_leaves_the_claim_of_a_gone_box_while_it_is_held() {
    let sandbox = Sandbox::new();
    let lock = paths::lock_file(sandbox.data(), "gone-0123456789ab");
    let _held = hold(&lock);

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(!output.status.success(), "{}", said(&output));
    assert!(lock.exists(), "gc removed a claim somebody holds");
}

#[test]
fn gc_proves_what_no_box_starts_from_is_unreferenced() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), "");
    sandbox.a_box(None);
    let live = put_image(&sandbox, &recipe_digest(sandbox.workspace()));
    let stale = put_image(&sandbox, &"b".repeat(64));
    let artifact = "a".repeat(64);
    let cached = sandbox.data().join("wormhole/artifacts").join(&artifact);
    std::fs::create_dir_all(cached.parent().expect("a directory")).expect("cache dir");
    std::fs::write(&cached, "some fetched bytes").expect("cached artifact");

    let looked = sandbox.wormhole(&["gc"]);
    assert!(looked.status.success(), "{}", said(&looked));
    assert!(
        said(&looked).contains("--unreferenced"),
        "the report never offered the flag:\n{}",
        said(&looked)
    );
    assert!(
        said(&looked).contains(&artifact),
        "the report does not name the cached artifact:\n{}",
        said(&looked)
    );

    let widened = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);
    assert!(widened.status.success(), "{}", said(&widened));
    assert!(!stale.exists(), "--unreferenced left the stale image");
    assert!(!cached.exists(), "--unreferenced left the cached artifact");
    assert!(live.exists(), "the image a kept box starts from was taken");
}

#[test]
fn gc_proves_nothing_while_a_box_recipe_cannot_be_read() {
    let sandbox = Sandbox::new();
    // The box's workspace is there but holds no manifest: no recipe to read.
    sandbox.a_box(None);
    let image = put_image(&sandbox, &"b".repeat(64));

    let output = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("unproven"), "{}", said(&output));
    assert!(image.exists(), "an image went on a gap in the evidence");
}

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

    let swept = sandbox.wormhole(&["gc", "--delete", "--unreferenced"]);

    assert!(swept.status.success(), "{}", said(&swept));
    assert!(
        said(&swept).contains(&stale),
        "the sweep did not name the stale checkout:\n{}",
        said(&swept)
    );
    assert!(paths::checkout_dir(sandbox.data(), &pinned).is_dir());
    assert!(paths::approval_file(sandbox.data(), &pinned).is_file());
    assert!(!paths::checkout_dir(sandbox.data(), &stale).exists());
    assert!(!paths::approval_file(sandbox.data(), &stale).exists());
}
