//! `wormhole remove`, `reset` and `rename` against a synthetic store, and what
//! `gc` can now prove about an image. No namespaces involved — every one of
//! these only reads and writes the host's own data home.

use std::path::{Path, PathBuf};

use wormhole_core::{manifest, paths, recipe, registry};

mod common;
use common::{a_record as record, keep_box as keep, said, wormhole};

/// The id a workspace's first box gets, so a test names boxes the way
/// wormhole does rather than inventing hex.
fn first_id(workspace: &Path) -> String {
    paths::box_id(workspace, 0)
}

#[test]
fn remove_takes_the_home_and_everything_in_it() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));

    let output = wormhole(data, &ws, &["remove", &id]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains(&format!("box {id} removed")));
    assert!(!home.exists(), "the home survived");
    assert!(
        !paths::record_file(data, &paths::box_key(&ws, &id)).exists(),
        "the record survived its box"
    );
}

/// A record says what a box is; with its home gone there is no box.
#[test]
fn gc_reclaims_a_record_whose_home_is_gone() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));
    std::fs::remove_dir_all(&home).expect("home gone");
    let orphan = paths::record_file(data, &paths::box_key(&ws, &id));

    let output = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!orphan.exists(), "the orphaned record survived");
}

/// The name is what a person types, so it is what `remove` has to take.
#[test]
fn remove_takes_the_name_you_gave_a_box() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, Some("api")));

    let output = wormhole(data, &ws, &["remove", "api"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "the home survived");
}

#[test]
fn remove_takes_several_boxes_at_once() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let homes: Vec<PathBuf> = (0..2)
        .map(|n| keep(data, &record(&ws, &paths::box_id(&ws, n), None)))
        .collect();
    let ids: Vec<String> = (0..2).map(|n| paths::box_id(&ws, n)).collect();

    let output = wormhole(data, &ws, &["remove", &ids[0], &ids[1]]);
    assert!(output.status.success(), "{}", said(&output));
    for home in &homes {
        assert!(!home.exists(), "{} survived", home.display());
    }
}

/// Half a list removed and the rest refused over a typo at the end is the
/// worst outcome this command can have. Every name is resolved first.
#[test]
fn remove_names_every_box_before_it_removes_any() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));

    let output = wormhole(data, &ws, &["remove", &id, "nosuchbox"]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("nosuchbox"), "{}", said(&output));
    assert!(home.exists(), "a box went while the command was refusing");
}

/// The claim is the only honest answer to "is this box running", and it
/// is the kernel's, so the test takes a real one.
#[test]
fn remove_refuses_a_running_box_and_says_what_to_do_first() {
    use nix::fcntl::{Flock, FlockArg};

    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));

    let lock = paths::lock_file(data, &paths::box_key(&ws, &id));
    std::fs::create_dir_all(lock.parent().expect("locks dir")).expect("locks dir");
    let file = std::fs::File::create(&lock).expect("lock file");
    let _held = Flock::lock(file, FlockArg::LockExclusiveNonblock).expect("the claim");

    let output = wormhole(data, &ws, &["remove", &id]);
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
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = paths::home_dir(data, &paths::box_key(&ws, &id));
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(home.join("history.jsonl"), "orphaned\n").expect("history");

    let output = wormhole(data, &ws, &["remove", &id]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "the unreadable home survived");
}

/// A name lives in the record, so a box with none has nothing to rename —
/// and the refusal says which command does work on it.
#[test]
fn rename_refuses_a_box_that_has_no_record_and_says_what_does() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    std::fs::create_dir_all(paths::home_dir(data, &paths::box_key(&ws, &id))).expect("home");

    let output = wormhole(data, &ws, &["rename", &id, "api"]);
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
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, Some("api")));

    let output = wormhole(data, &ws, &["reset", "api"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.join("history.jsonl").exists(), "history survived");
    let kept = common::kept_record(data, &home);
    assert_eq!(kept.id, id);
    assert_eq!(kept.alias.as_deref(), Some("api"));
    assert_eq!(kept.workspace, ws);
}

#[test]
fn rename_sets_the_name_without_starting_the_box() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));

    let output = wormhole(data, &ws, &["rename", &id, "api"]);
    assert!(output.status.success(), "{}", said(&output));
    let kept = common::kept_record(data, &home);
    assert_eq!(kept.alias.as_deref(), Some("api"));
    // And the name now names it everywhere else.
    let listed = wormhole(data, &ws, &["ps", "--all"]);
    assert!(said(&listed).contains("api"), "{}", said(&listed));
}

#[test]
fn rename_refuses_a_name_another_box_here_already_answers_to() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    keep(data, &record(&ws, &paths::box_id(&ws, 0), Some("api")));
    let second = paths::box_id(&ws, 1);
    keep(data, &record(&ws, &second, None));

    let output = wormhole(data, &ws, &["rename", &second, "api"]);
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("already names"), "{}", said(&output));
}

/// One recipe, one image directory named by its digest — the shape `gc`
/// has to reason about.
fn recipe(workspace: &Path) -> String {
    let text = format!(
        "version = {}\n[image]\nbase = \"https://x.test/r.tar.gz\"\nbase_sha256 = \"{}\"\n",
        manifest::VERSION,
        "a".repeat(64)
    );
    std::fs::write(workspace.join("wormhole.toml"), &text).expect("manifest");
    recipe::digest(&manifest::parse(&text).expect("valid").image)
}

fn put_image(data_home: &Path, digest: &str) -> PathBuf {
    let dir = paths::image_dir(data_home, digest);
    std::fs::create_dir_all(&dir).expect("image dir");
    std::fs::write(dir.join("marker"), "a gigabyte, in spirit").expect("image file");
    dir
}

/// The gap this closes: every version bump left an image behind and
/// nothing could ever prove it was safe to take.
#[test]
fn gc_proves_an_image_no_box_starts_from_is_unreferenced() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let used = recipe(&ws);
    keep(data, &record(&ws, &first_id(&ws), None));
    let live = put_image(data, &used);
    let stale = put_image(data, &"b".repeat(64));

    let looked = wormhole(data, &ws, &["gc"]);
    assert!(looked.status.success(), "{}", said(&looked));
    assert!(said(&looked).contains("unreferenced"), "{}", said(&looked));
    assert!(
        said(&looked).contains("--unreferenced"),
        "the report never offered the flag:\n{}",
        said(&looked)
    );

    // A bare `--delete` is the smaller, certain claim: it leaves this.
    let deleted = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(deleted.status.success(), "{}", said(&deleted));
    assert!(stale.exists(), "a bare --delete took an unreferenced image");

    let widened = wormhole(data, &ws, &["gc", "--delete", "--unreferenced"]);
    assert!(widened.status.success(), "{}", said(&widened));
    assert!(!stale.exists(), "--unreferenced left the stale image");
    assert!(live.exists(), "the image a kept box starts from was taken");
}

/// One unreadable recipe may be the very one that references an image, so
/// an incomplete answer proves nothing — and says which it is.
#[test]
fn gc_proves_nothing_while_a_box_recipe_cannot_be_read() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    // A workspace that is still there and holds no manifest at all.
    keep(data, &record(&ws, &first_id(&ws), None));
    let image = put_image(data, &"b".repeat(64));

    let output = wormhole(data, &ws, &["gc", "--delete", "--unreferenced"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("unproven"), "{}", said(&output));
    assert!(image.exists(), "an image went on a gap in the evidence");
}

/// A running box is copied from its image, and under `rootfs = "readonly"`
/// it *is* the image. Nothing may take it while the box is in flight.
#[test]
fn gc_keeps_the_image_a_running_box_is_using() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    recipe(&ws);
    let digest = "b".repeat(64);
    let image = put_image(data, &digest);

    let pid = std::process::id();
    let dir = paths::box_dir(data, pid);
    std::fs::create_dir_all(&dir).expect("box dir");
    let entry = registry::Entry {
        pid,
        box_id: first_id(&ws),
        key: None,
        workspace: ws.clone(),
        image: image.display().to_string(),
        agent: Some("claude".to_owned()),
        name: None,
        alias: None,
        started_unix: 1,
    };
    std::fs::write(
        dir.join("box.toml"),
        registry::to_toml(&entry).expect("toml"),
    )
    .expect("entry");

    let output = wormhole(data, &ws, &["gc", "--delete", "--unreferenced"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(image.exists(), "the image a running box uses was taken");
}

/// `rm` leaves the lock file behind on purpose. `gc` is what reclaims it,
/// and only once the box it claims is provably gone.
#[test]
fn gc_reclaims_a_lock_whose_box_is_gone() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let id = first_id(&ws);
    let orphan = paths::lock_file(data, &paths::box_key(&ws, &id));
    std::fs::create_dir_all(orphan.parent().expect("locks dir")).expect("locks dir");
    std::fs::write(&orphan, "").expect("lock");

    let output = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!orphan.exists(), "the orphaned lock survived");
}

/// A role box whose projects are all gone, of a role any workspace may
/// resume from.
fn a_role_box_nowhere(data: &Path, resume: &str) -> (PathBuf, PathBuf) {
    let role = common::a_role(&data.join("role"), resume);
    let (_, home) = common::a_role_box(data, &data.join("gone"), &role);
    (home, role)
}

/// Every project it ran in may be gone; the next one started with its
/// role still resumes it, so nothing proves it unwanted.
#[test]
fn gc_keeps_a_shared_box_whose_workspaces_are_gone() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let (home, _role) = a_role_box_nowhere(data, "resume = \"anywhere\"\n");

    let output = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(home.exists(), "a box any workspace may resume was taken");
}

/// No start can resolve a role that is gone, and a start from any other
/// role is refused, so the box can never run again.
#[test]
fn gc_takes_a_box_whose_role_is_gone() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let (home, role) = a_role_box_nowhere(data, "resume = \"anywhere\"\n");
    std::fs::remove_dir_all(&role).expect("role gone");

    let output = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists(), "a box nothing can start was kept");
}

/// A build's claim sits beside the box claims and has no home. Unlinked
/// while held, the next builder locks a new file and two processes write
/// one `.partial`.
#[test]
fn gc_never_takes_a_build_claim() {
    use nix::fcntl::{Flock, FlockArg};

    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let ws = common::a_dir(data, "proj");
    let lock = paths::build_lock(data, &"c".repeat(64));
    std::fs::create_dir_all(lock.parent().expect("locks dir")).expect("locks dir");
    let file = std::fs::File::create(&lock).expect("lock file");
    let _held = Flock::lock(file, FlockArg::LockExclusiveNonblock).expect("the build claim");

    let output = wormhole(data, &ws, &["gc", "--delete"]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(lock.exists(), "a held build claim was removed");
}

/// A home whose workspace is gone, which a bare `--delete` would take.
fn a_home_gc_would_take(data: &Path) -> (PathBuf, String) {
    let ws = common::a_dir(data, "gone");
    let id = first_id(&ws);
    let home = keep(data, &record(&ws, &id, None));
    std::fs::remove_dir_all(&ws).expect("workspace gone");
    (home, paths::box_key(&ws, &id))
}

fn hold(lock: &Path) -> nix::fcntl::Flock<std::fs::File> {
    std::fs::create_dir_all(lock.parent().expect("locks dir")).expect("locks dir");
    let file = std::fs::File::create(lock).expect("lock file");
    nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock)
        .map_err(|(_, e)| e)
        .expect("the claim")
}

#[test]
fn gc_takes_a_home_nothing_can_start_again() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (home, _) = a_home_gc_would_take(data);

    let output = wormhole(data, data, &["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(!home.exists());
}

#[test]
fn gc_calls_the_home_of_a_running_box_live() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (home, key) = a_home_gc_would_take(data);
    let pid = std::process::id();
    let dir = paths::box_dir(data, pid);
    std::fs::create_dir_all(&dir).expect("box dir");
    let entry = registry::Entry {
        pid,
        box_id: paths::key_id(&key).expect("an id").to_owned(),
        key: Some(key),
        workspace: data.join("gone"),
        image: "/i".to_owned(),
        agent: None,
        name: None,
        alias: None,
        started_unix: 1,
    };
    std::fs::write(
        dir.join("box.toml"),
        registry::to_toml(&entry).expect("toml"),
    )
    .expect("entry");

    let output = wormhole(data, data, &["gc", "--delete"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("is running"), "{}", said(&output));
    assert!(home.exists(), "gc took the home of a running box");
}

#[test]
fn gc_does_not_take_a_home_whose_claim_is_held() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (home, key) = a_home_gc_would_take(data);
    let _claim = hold(&paths::lock_file(data, &key));

    let output = wormhole(data, data, &["gc", "--delete"]);

    assert!(!output.status.success(), "{}", said(&output));
    assert!(home.exists(), "gc took a home somebody holds");
}

#[test]
fn gc_leaves_a_build_in_progress_and_takes_one_that_died() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let building = "c".repeat(64);
    let died = "d".repeat(64);
    let in_progress = paths::partial(&put_image(data, &building));
    std::fs::rename(paths::image_dir(data, &building), &in_progress).expect("partial");
    let left_over = paths::partial(&put_image(data, &died));
    std::fs::rename(paths::image_dir(data, &died), &left_over).expect("partial");
    let _claim = hold(&paths::build_lock(data, &building));

    let output = wormhole(data, data, &["gc", "--delete", "--unreferenced"]);

    assert!(output.status.success(), "{}", said(&output));
    assert!(in_progress.exists(), "gc took a build in progress");
    assert!(!left_over.exists(), "gc left a build that died");
}

#[test]
fn a_start_that_fails_leaves_a_box_the_next_start_resumes() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path().join("data");
    let ws = common::a_dir(temp.path(), "proj");
    common::a_role(&ws, "");
    let homes = || -> Vec<PathBuf> {
        std::fs::read_dir(data.join("wormhole/homes"))
            .expect("homes")
            .map(|entry| entry.expect("entry").path())
            .collect()
    };

    let first = wormhole(&data, &ws, &["box", "--", "/bin/true"]);
    assert!(!first.status.success(), "the base cannot be fetched");
    let kept = homes();
    assert_eq!(kept.len(), 1, "{kept:?}");
    common::kept_record(&data, &kept[0]);

    let second = wormhole(&data, &ws, &["box", "--", "/bin/true"]);
    assert!(said(&second).contains("(resumed)"), "{}", said(&second));
    assert_eq!(homes(), kept, "a retry made another box");
    let store = wormhole(&data, &ws, &["gc"]);
    assert!(!said(&store).contains("unproven"), "{}", said(&store));
}

#[test]
fn gc_keeps_the_checkout_a_role_is_pinned_to_and_offers_the_rest() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path().join("data");
    let config = temp.path().join("config");
    let pinned = "a".repeat(40);
    let stale = "b".repeat(40);
    for sha in [&pinned, &stale] {
        let checkout = paths::checkout_dir(&data, sha);
        std::fs::create_dir_all(&checkout).expect("checkout");
        std::fs::write(checkout.join("wormhole.toml"), "a role").expect("file");
        std::fs::write(paths::approval_file(&data, sha), "approved").expect("approval");
    }
    let role = paths::role_dir(&config, "mine");
    std::fs::create_dir_all(&role).expect("role");
    let pointer = wormhole_core::source::to_toml(&wormhole_core::source::Source {
        url: "https://example.test/you/role".to_owned(),
        sha: pinned.clone(),
    })
    .expect("pointer");
    std::fs::write(role.join(wormhole_core::source::POINTER), pointer).expect("pointer");
    let gc = |args: &[&str]| {
        common::binary()
            .args(args)
            .current_dir(temp.path())
            .env("XDG_DATA_HOME", &data)
            .env("XDG_CONFIG_HOME", &config)
            .output()
            .expect("wormhole should spawn")
    };

    let looked = gc(&["gc"]);
    assert!(said(&looked).contains(&stale), "{}", said(&looked));
    let swept = gc(&["gc", "--delete", "--unreferenced"]);

    assert!(swept.status.success(), "{}", said(&swept));
    assert!(paths::checkout_dir(&data, &pinned).is_dir());
    assert!(paths::approval_file(&data, &pinned).is_file());
    assert!(!paths::checkout_dir(&data, &stale).exists());
    assert!(!paths::approval_file(&data, &stale).exists());
}
