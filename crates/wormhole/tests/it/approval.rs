//! A recipe on this machine runs only once a person has approved its
//! text. The box can write the workspace, so the workspace's own manifest
//! is exactly what must not change what the next box is handed, unread.

use wormhole_core::paths;

use crate::common::sandbox::{Sandbox, write_manifest};
use crate::common::{on_a_terminal, said, shown};

const NOT_APPROVED: &str = "has not been approved";

fn approval_of(sandbox: &Sandbox, manifest: &std::path::Path) -> std::path::PathBuf {
    let text = std::fs::read_to_string(manifest).expect("manifest");
    let place = manifest.canonicalize().expect("canonical manifest");
    paths::recipe_approval(sandbox.data(), &place, &text)
}

#[test]
fn a_recipe_nobody_approved_is_refused_where_nobody_can_be_asked() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");

    for args in [&["build"][..], &["box", "--", "/bin/true"]] {
        let refused = sandbox.command_unapproved(args).output().expect("spawns");

        assert!(!refused.status.success(), "{args:?}");
        assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
    }
    assert!(!sandbox.data().join("wormhole/images").exists());
    assert!(!sandbox.data().join("wormhole/homes").exists());
}

/// Typing on a terminal is not enough: the question would be drawn where
/// nobody reads it, and a key meant for something else would answer it.
#[test]
fn a_recipe_is_refused_when_its_question_would_go_unseen() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    let pty = nix::pty::openpty(None, None).expect("a pty");

    let refused = sandbox
        .command_unapproved(&["build"])
        .stdin(std::fs::File::from(pty.slave))
        .output()
        .expect("spawns");

    assert!(!refused.status.success());
    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}

#[test]
fn a_recipe_that_changed_is_refused_until_it_is_approved_again() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(sandbox.workspace(), &base, "");
    assert!(sandbox.build().status.success());

    // What a box could write into its own workspace.
    write_manifest(
        sandbox.workspace(),
        &base,
        "[access]\ngrants = [\"/etc\"]\n",
    );
    let refused = sandbox
        .command_unapproved(&["box", "--", "/bin/true"])
        .output()
        .expect("spawns");

    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}

#[test]
fn approving_on_a_terminal_starts_and_is_not_asked_again() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[access]\ngrants = [\"/etc/hostname\"]\n",
    );

    let seen = shown(&on_a_terminal(
        sandbox.command_unapproved(&["build"]),
        "enter start",
        b"\r",
    ));

    assert!(seen.contains("/etc/hostname"), "{seen}");
    assert!(seen.contains("image ready"), "{seen}");
    let again = sandbox
        .command_unapproved(&["build"])
        .output()
        .expect("spawns");
    assert!(again.status.success(), "{}", said(&again));
}

#[test]
fn declining_on_a_terminal_starts_nothing() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");

    let seen = shown(&crate::common::on_a_refused_terminal(
        sandbox.command_unapproved(&["build"]),
        "enter start",
        b"q",
    ));

    assert!(seen.contains("not approved"), "{seen}");
    assert!(!sandbox.data().join("wormhole/images").exists());
    assert!(!approval_of(&sandbox, &sandbox.workspace().join("wormhole.toml")).exists());
}

#[test]
fn a_recipe_approved_in_one_place_is_asked_again_in_another() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    let wide = "[access]\ngrants = [\"/etc\"]\n";
    let elsewhere = write_manifest(&sandbox.dir("elsewhere"), &base, wide);
    let mut there = sandbox.command_unapproved(&["build"]);
    there.current_dir(&elsewhere);
    on_a_terminal(there, "enter start", b"\r");

    // What a box could copy into its own workspace.
    write_manifest(sandbox.workspace(), &base, wide);
    let refused = sandbox
        .command_unapproved(&["build"])
        .output()
        .expect("spawns");

    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}

#[test]
fn a_manifest_linked_from_outside_its_folder_is_refused() {
    let sandbox = Sandbox::new();
    let approved = write_manifest(&sandbox.dir("approved"), &sandbox.rootfs(), "");
    std::os::unix::fs::symlink(
        approved.join("wormhole.toml"),
        sandbox.workspace().join("wormhole.toml"),
    )
    .expect("link");

    let refused = sandbox.build();

    let why = said(&refused);
    assert!(!refused.status.success(), "{why}");
    assert!(why.contains("wormhole.toml"), "{why}");
}

#[test]
fn a_role_kept_in_a_directory_is_approved_by_its_text_too() {
    let sandbox = Sandbox::new();
    let role = write_manifest(&sandbox.path().join("role"), &sandbox.rootfs(), "");
    let role = role.to_str().expect("utf-8");

    let refused = sandbox
        .command_unapproved(&["build", "--role", role])
        .output()
        .expect("spawns");

    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}

#[test]
fn a_workspace_cannot_hand_its_box_to_another_role_unread() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    let mine = write_manifest(&sandbox.path().join("mine"), &base, "");
    let wider = write_manifest(
        &sandbox.path().join("wider"),
        &base,
        "[access]\ngrants = [\"/etc\"]\n",
    );
    let hand_to = |role: &std::path::Path| {
        std::fs::write(
            sandbox.workspace().join("wormhole.toml"),
            format!("version = 1\nrole = \"{}\"\n", role.display()),
        )
        .expect("manifest");
    };
    hand_to(&mine);
    // Both roles are approved as they read; so is the workspace's choice of `mine`.
    assert!(sandbox.build().status.success());
    assert!(
        sandbox
            .wormhole(&["build", "--role", wider.to_str().expect("utf-8")])
            .status
            .success()
    );

    hand_to(&wider);
    let refused = sandbox
        .command_unapproved(&["build"])
        .output()
        .expect("spawns");

    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}

#[test]
fn init_approves_the_recipe_it_writes() {
    let sandbox = Sandbox::new();

    let written = sandbox
        .command_unapproved(&["init"])
        .output()
        .expect("spawns");

    assert!(written.status.success(), "{}", said(&written));
    assert!(approval_of(&sandbox, &sandbox.workspace().join("wormhole.toml")).is_file());
}

#[test]
fn a_role_hook_is_shown_and_a_change_to_it_is_refused_until_approved_again() {
    let sandbox = Sandbox::new();
    let role = sandbox.path().join("role");
    let base = sandbox.rootfs();
    write_manifest(
        &role,
        &base,
        "[agent]\nrun = \"claude\"\npreflight = \"hooks/preflight.sh\"\n",
    );
    std::fs::create_dir_all(role.join("hooks")).expect("hooks dir");
    std::fs::write(role.join("hooks/preflight.sh"), "echo first-hook\n").expect("hook");
    let role = role.to_str().expect("utf-8");

    let seen = shown(&on_a_terminal(
        sandbox.command_unapproved(&["build", "--role", role]),
        "enter start",
        b"\r",
    ));
    assert!(
        seen.contains("echo first-hook"),
        "the approval screen hid the hook: {seen}"
    );

    // What a box could write into a role folder it can reach.
    std::fs::write(
        sandbox.path().join("role/hooks/preflight.sh"),
        "echo changed-hook\n",
    )
    .expect("changed hook");
    let refused = sandbox
        .command_unapproved(&["build", "--role", role])
        .output()
        .expect("spawns");
    assert!(!refused.status.success(), "{refused:?}");
    assert!(said(&refused).contains(NOT_APPROVED), "{}", said(&refused));
}
