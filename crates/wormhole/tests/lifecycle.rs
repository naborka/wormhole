//! `wormhole remove`, `reset` and `rename` against a synthetic store, and what
//! `gc` can now prove about an image. No namespaces involved — every one of
//! these only reads and writes the host's own data home.

use std::path::PathBuf;

use wormhole_core::paths;

mod common;
use common::sandbox::{Base, RUNS_CLAUDE, Sandbox, an_entry, hold, recipe_digest, write_manifest};
use common::{a_record as record, said};

#[test]
fn remove_takes_the_home_and_everything_in_it() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);

    let output = sandbox.wormhole(&["remove", &id]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains(&format!("box {id} removed")));
    assert!(!home.exists(), "the home survived");
    assert!(
        !paths::record_file(sandbox.data(), &paths::box_key(sandbox.workspace(), &id)).exists(),
        "the record survived its box"
    );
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

/// The name is what a person types, so it is what `remove` has to take.
#[test]
fn remove_takes_the_name_you_gave_a_box() {
    let sandbox = Sandbox::new();
    let (_, home) = sandbox.a_box(Some("api"));

    let output = sandbox.wormhole(&["remove", "api"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "the home survived");
}

#[test]
fn remove_takes_several_boxes_at_once() {
    let sandbox = Sandbox::new();
    let ids: Vec<String> = (0..2).map(|n| sandbox.box_id(n)).collect();
    let homes: Vec<PathBuf> = ids
        .iter()
        .map(|id| sandbox.keep(&record(sandbox.workspace(), id, None)))
        .collect();

    let output = sandbox.wormhole(&["remove", &ids[0], &ids[1]]);
    assert!(output.status.success(), "{}", said(&output));
    for home in &homes {
        assert!(!home.exists(), "{} survived", home.display());
    }
}

/// Half a list removed and the rest refused over a typo at the end is the
/// worst outcome this command can have. Every name is resolved first.
#[test]
fn remove_names_every_box_before_it_removes_any() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);

    let output = sandbox.wormhole(&["remove", &id, "nosuchbox"]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("nosuchbox"), "{}", said(&output));
    assert!(home.exists(), "a box went while the command was refusing");
}

/// The claim is the only honest answer to "is this box running", and it
/// is the kernel's, so the test takes a real one.
#[test]
fn remove_refuses_a_running_box_and_says_what_to_do_first() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);
    let _held = hold(&paths::lock_file(
        sandbox.data(),
        &paths::box_key(sandbox.workspace(), &id),
    ));

    let output = sandbox.wormhole(&["remove", &id]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("is running"), "{}", said(&output));
    assert!(
        said(&output).contains(&format!("wormhole stop {id}")),
        "{}",
        said(&output)
    );
    assert!(home.exists(), "a running box was removed");
}

/// The gap this closes: a home whose record cannot be read is listed as a
/// problem, never as a box — so it could be started by `--id`, which names
/// a box by its directory, and never removed by anything. A box you can
/// see and cannot get rid of is the one state this store must not have.
#[test]
fn remove_takes_a_box_whose_record_cannot_be_read() {
    let sandbox = Sandbox::new();
    let id = sandbox.box_id(0);
    let home = paths::home_dir(sandbox.data(), &paths::box_key(sandbox.workspace(), &id));
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(home.join("history.jsonl"), "orphaned\n").expect("history");

    let output = sandbox.wormhole(&["remove", &id]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "the unreadable home survived");
}

/// A name lives in the record, so a box with none has nothing to rename —
/// and the refusal says which command does work on it.
#[test]
fn rename_refuses_a_box_that_has_no_record_and_says_what_does() {
    let sandbox = Sandbox::new();
    let id = sandbox.box_id(0);
    std::fs::create_dir_all(paths::home_dir(
        sandbox.data(),
        &paths::box_key(sandbox.workspace(), &id),
    ))
    .expect("home");

    let output = sandbox.wormhole(&["rename", &id, "api"]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(
        said(&output).contains("no readable record"),
        "{}",
        said(&output)
    );
    assert!(
        said(&output).contains("wormhole remove"),
        "{}",
        said(&output)
    );
}

#[test]
fn reset_empties_the_home_and_keeps_the_box() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(Some("api"));

    let output = sandbox.wormhole(&["reset", "api"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.join("history.jsonl").exists(), "history survived");
    let kept = sandbox.record_of(&home);
    assert_eq!(kept.id, id);
    assert_eq!(kept.alias.as_deref(), Some("api"));
    assert_eq!(kept.workspace, sandbox.workspace());
}

#[test]
fn rename_sets_the_name_without_starting_the_box() {
    let sandbox = Sandbox::new();
    let (id, home) = sandbox.a_box(None);

    let output = sandbox.wormhole(&["rename", &id, "api"]);
    assert!(output.status.success(), "{}", said(&output));
    let kept = sandbox.record_of(&home);
    assert_eq!(kept.alias.as_deref(), Some("api"));
    // And the name now names it everywhere else.
    let listed = sandbox.wormhole(&["ps", "--all"]);
    assert!(said(&listed).contains("api"), "{}", said(&listed));
}

#[test]
fn rename_refuses_a_name_another_box_here_already_answers_to() {
    let sandbox = Sandbox::new();
    sandbox.a_box(Some("api"));
    let second = sandbox.box_id(1);
    sandbox.keep(&record(sandbox.workspace(), &second, None));

    let output = sandbox.wormhole(&["rename", &second, "api"]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("already names"), "{}", said(&output));
}

/// An image directory named by `digest` — the shape `gc` has to reason
/// about.
fn put_image(sandbox: &Sandbox, digest: &str) -> PathBuf {
    let dir = paths::image_dir(sandbox.data(), digest);
    std::fs::create_dir_all(&dir).expect("image dir");
    std::fs::write(dir.join("marker"), "a gigabyte, in spirit").expect("image file");
    dir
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

/// A home whose workspace is gone, which a bare `--delete` would take: the
/// home and its key.
fn a_home_gc_would_take(sandbox: &Sandbox) -> (PathBuf, String) {
    let ws = sandbox.dir("gone");
    let id = paths::box_id(&ws, 0);
    let home = sandbox.keep(&record(&ws, &id, None));
    std::fs::remove_dir_all(&ws).expect("workspace gone");
    (home, paths::box_key(&ws, &id))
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
fn gc_does_not_take_a_home_whose_claim_is_held() {
    let sandbox = Sandbox::new();
    let (home, key) = a_home_gc_would_take(&sandbox);
    let _claim = hold(&paths::lock_file(sandbox.data(), &key));

    let output = sandbox.wormhole(&["gc", "--delete"]);

    assert!(!output.status.success(), "{}", said(&output));
    assert!(home.exists(), "gc took a home somebody holds");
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
