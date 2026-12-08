//! `wormhole init`: the starter manifest it writes into a workspace.

use crate::common::sandbox::{Sandbox, stderr};

#[test]
fn init_never_writes_over_a_manifest_already_here() {
    let sandbox = Sandbox::new();
    let path = sandbox.workspace().join("wormhole.toml");
    std::fs::write(&path, "version = 1\n").expect("an existing manifest");

    let refused = sandbox.wormhole(&["init"]);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("already"), "{}", stderr(&refused));
    assert_eq!(
        std::fs::read_to_string(&path).expect("still there"),
        "version = 1\n"
    );
}

#[test]
fn the_starter_grants_only_git_writes_and_hands_over_no_login() {
    let sandbox = Sandbox::new();
    sandbox.wormhole(&["init"]);
    let text =
        std::fs::read_to_string(sandbox.workspace().join("wormhole.toml")).expect("manifest");
    let manifest = wormhole_core::manifest::parse(&text).expect("parses");
    assert_eq!(manifest.access.grants, Vec::<String>::new());
    assert_eq!(
        manifest.access.writable,
        vec![wormhole_core::mount_plan::GIT.to_owned()]
    );
    assert_eq!(
        manifest.access.credentials,
        wormhole_core::manifest::Credentials::None
    );
}
