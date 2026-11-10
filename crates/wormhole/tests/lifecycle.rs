//! `wormhole remove`, `reset` and `rename` against a synthetic store. No
//! namespaces: each only reads and writes the host's own data home.

use std::path::PathBuf;

use wormhole_core::paths;

mod common;
use common::sandbox::{Sandbox, hold};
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
