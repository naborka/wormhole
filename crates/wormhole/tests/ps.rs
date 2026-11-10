//! `wormhole ps` against a synthetic registry: listing, reaping, and the
//! empty case. No namespaces involved — `ps` only reads the host.

use std::path::Path;

mod common;
use common::sandbox::{Sandbox, an_entry, stderr, stdout, write_manifest};

fn write_home(sandbox: &Sandbox, key: &str, id: &str) {
    let mut record = common::a_record(Path::new("/home/me/proj"), id, Some("api"));
    record.key = key.to_owned();
    record.role = Some("alphaca".to_owned());
    record.source = Some("/home/me/roles/alphaca".to_owned());
    sandbox.keep(&record);
}

fn write_entry(sandbox: &Sandbox, pid: u32) {
    let mut entry = an_entry(pid, Path::new("/home/me/proj"), "0123456789ab");
    entry.agent = Some("claude".to_owned());
    entry.name = Some("architect".to_owned());
    entry.alias = Some("api".to_owned());
    sandbox.register(&entry);
}

#[test]
fn no_boxes_says_so() {
    let sandbox = Sandbox::new();
    let output = sandbox.wormhole(&["ps"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "no boxes running\n");
}

#[test]
fn a_running_box_is_listed_with_its_name_and_agent() {
    let sandbox = Sandbox::new();
    write_entry(&sandbox, std::process::id());
    let output = sandbox.wormhole(&["ps"]);
    assert!(output.status.success());
    let listing = stdout(&output);
    for cell in ["architect", "claude", "/home/me/proj"] {
        assert!(listing.contains(cell), "{listing}");
    }
}

/// Every wormhole on the host scans this directory while another writes
/// it. One entry it cannot read is that box's problem, not the listing's:
/// `ps` must still show the others and still succeed.
#[test]
fn an_unreadable_entry_does_not_take_the_listing_down_with_it() {
    let sandbox = Sandbox::new();
    write_entry(&sandbox, std::process::id());
    let live_but_corrupt = sandbox
        .data()
        .join("wormhole/boxes")
        .join(std::os::unix::process::parent_id().to_string());
    std::fs::create_dir_all(&live_but_corrupt).expect("box dir");
    std::fs::write(live_but_corrupt.join("box.toml"), "pid = \"half a line").expect("corrupt");

    let output = sandbox.wormhole(&["ps"]);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout(&output).contains("architect"), "{output:?}");
    assert!(stderr(&output).contains("unreadable entry"), "{output:?}");
}

/// A home with no record in it — what a box start that died before
/// writing one leaves behind. `ps --all` names it once and still lists
/// every box it could read.
#[test]
fn an_unreadable_home_is_named_once_and_hides_none_of_the_others() {
    let sandbox = Sandbox::new();
    write_home(&sandbox, "proj-0123456789ab", "0123456789ab");
    std::fs::create_dir_all(sandbox.data().join("wormhole/homes/proj-ffffffffffff")).expect("home");

    let output = sandbox.wormhole(&["ps", "--all"]);
    assert!(output.status.success(), "{output:?}");
    let listing = stdout(&output);
    assert!(listing.contains("0123456789ab"), "{listing}");
    let said = stderr(&output);
    assert_eq!(
        said.matches("holds no box record").count(),
        1,
        "said once, not per scan: {said}"
    );
    assert!(said.contains("proj-ffffffffffff"), "{said}");
}

/// One unreadable box is that box's problem; a store that cannot be read
/// at all is everybody's. "No boxes" would be a lie, so `ps` refuses
/// instead of printing one. A file where the directory belongs is the
/// portable way to make the read fail — a mode nobody can bypass.
#[test]
fn a_registry_that_cannot_be_read_is_refused_not_reported_as_empty() {
    let sandbox = Sandbox::new();
    std::fs::create_dir_all(sandbox.data().join("wormhole")).expect("data home");
    std::fs::write(sandbox.data().join("wormhole/boxes"), "not a directory").expect("blocker");

    let output = sandbox.wormhole(&["ps"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("cannot read"), "{output:?}");
}

#[test]
fn homes_that_cannot_be_read_are_refused_not_reported_as_empty() {
    let sandbox = Sandbox::new();
    std::fs::create_dir_all(sandbox.data().join("wormhole")).expect("data home");
    std::fs::write(sandbox.data().join("wormhole/homes"), "not a directory").expect("blocker");

    let output = sandbox.wormhole(&["ps", "--all"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("cannot read"), "{output:?}");
}

/// A box killed between creating its directory and writing its entry
/// leaves a directory with no entry at all. Its pid is in the name, so it
/// is still reapable — nothing about a dead box should need its file.
#[test]
fn a_dead_box_that_never_wrote_an_entry_is_still_reaped() {
    let sandbox = Sandbox::new();
    let dead = 4_000_000; // beyond any default pid_max
    let dir = sandbox.data().join("wormhole/boxes").join(dead.to_string());
    std::fs::create_dir_all(dir.join("root")).expect("box dir");

    assert!(sandbox.wormhole(&["ps"]).status.success());
    assert!(!dir.exists(), "an entryless dead box survived");
}

#[test]
fn a_dead_box_root_is_deleted_after_the_listing_has_exited() {
    let sandbox = Sandbox::new();
    let boxes = sandbox.data().join("wormhole/boxes");
    let root = boxes.join("4000000/root");
    for dir in 0..200 {
        let dir = root.join(dir.to_string());
        std::fs::create_dir_all(&dir).expect("root copy");
        for file in 0..50 {
            std::fs::write(dir.join(file.to_string()), "x").expect("file");
        }
    }

    assert!(sandbox.wormhole(&["ps"]).status.success());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let left = || std::fs::read_dir(&boxes).expect("boxes").count();
    while left() > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(left(), 0, "a dead box's root copy was left on the disk");
}

/// A box that died without cleanup must not haunt the listing: its entry
/// is removed, not just skipped.
#[test]
fn a_dead_box_entry_is_reaped() {
    let sandbox = Sandbox::new();
    let dead = 4_000_000; // beyond any default pid_max
    write_entry(&sandbox, dead);
    let output = sandbox.wormhole(&["ps"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "no boxes running\n");
    assert!(
        !sandbox
            .data()
            .join("wormhole/boxes")
            .join(dead.to_string())
            .exists(),
        "stale entry survived"
    );
}

/// `ps <id|name>` is the one box: its row, and the environment it runs
/// under with secrets masked.
#[test]
fn one_running_box_shows_its_row_and_its_environment() {
    let sandbox = Sandbox::new();
    let pid = std::process::id();
    write_entry(&sandbox, pid);
    let mut baked = wormhole_core::boxenv::BakedEnv::new();
    baked.insert(
        "CONTEXT7_API_KEY".to_owned(),
        wormhole_core::boxenv::Var {
            value: "hunter2".to_owned(),
            source: wormhole_core::boxenv::Source::Store,
            secret: true,
        },
    );
    std::fs::write(
        wormhole_core::paths::baked_env(&wormhole_core::paths::box_dir(sandbox.data(), pid)),
        wormhole_core::boxenv::to_toml(&baked).expect("toml"),
    )
    .expect("env written");

    for wanted in ["0123456789ab", "api"] {
        let output = sandbox.wormhole(&["ps", wanted]);
        assert!(output.status.success(), "{output:?}");
        let shown = stdout(&output);
        for cell in [
            "architect",
            &format!("running {pid}"),
            "CONTEXT7_API_KEY",
            "store",
        ] {
            assert!(shown.contains(cell), "{wanted}: {shown}");
        }
        assert!(!shown.contains("hunter2"), "{shown}");
    }
}

#[test]
fn a_box_nobody_has_is_refused_by_name() {
    let sandbox = Sandbox::new();
    let output = sandbox.wormhole(&["ps", "ghost"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("ghost"), "{output:?}");
}

/// The gap this closes: a box's record has always carried every workspace
/// it served, and every surface said `+N` and stopped. A fact reachable
/// only from a panel is a fact no script can have.
#[test]
fn ps_names_every_workspace_one_box_has_served() {
    let sandbox = Sandbox::new();
    let here = sandbox.workspace();
    let other = sandbox.dir("other");
    let gone = sandbox.path().join("deleted");

    let id = sandbox.box_id(0);
    let mut record = common::a_record(here, &id, None);
    record.earlier = vec![other.clone(), gone.clone()];
    sandbox.keep(&record);

    let said = common::said(&sandbox.wormhole(&["ps", &id]));

    // The row still says `+2`; the block under it says which two.
    assert!(said.contains("+2"), "{said}");
    assert!(said.contains("workspaces:"), "{said}");
    assert!(
        line_of(&said, &here.display().to_string()).ends_with("(last used)"),
        "{said}"
    );
    assert!(said.contains(&other.display().to_string()), "{said}");
    assert!(
        line_of(&said, &gone.display().to_string()).ends_with("(gone)"),
        "{said}"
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

/// The one line of `said` that names `what`, trimmed. The table pads to
/// its widest cell, so a test that asserted on the padding would be
/// asserting on the other rows.
fn line_of<'a>(said: &'a str, what: &str) -> &'a str {
    said.lines()
        .rfind(|line| line.contains(what))
        .unwrap_or_else(|| panic!("nothing named {what} in:\n{said}"))
        .trim()
}
