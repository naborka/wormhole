//! What a start writes into a kept home, when the home is hostile: the
//! agent owns it, so a link left there must never lead a start onto the
//! host. Seeding happens before any namespace, so these run anywhere and
//! the box's own exit status is ignored.

use std::path::Path;

mod common;
use common::sandbox::{Sandbox, stderr, write_manifest};

/// A workspace whose image is built, so a start gets as far as seeding.
/// `agent` is the body of `[agent]`.
fn built(agent: &str) -> Sandbox {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        &format!("[agent]\n{agent}"),
    );
    assert!(sandbox.build().status.success());
    sandbox
}

/// Adds to the workspace's manifest and builds what it now names.
fn rebuilt_with(sandbox: &Sandbox, more: &str) {
    let manifest = sandbox.workspace().join("wormhole.toml");
    let mut text = std::fs::read_to_string(&manifest).expect("manifest");
    text.push_str(more);
    std::fs::write(&manifest, text).expect("manifest");
    assert!(sandbox.build().status.success());
}

fn plant(link: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(link);
    let _ = std::fs::remove_file(link);
    std::os::unix::fs::symlink(to, link).expect("planted");
}

#[test]
fn a_directory_link_in_the_home_does_not_lead_a_start_onto_the_host() {
    let sandbox = built("run = \"claude\"\npreflight = \"hook.sh\"\n");
    std::fs::write(sandbox.workspace().join("hook.sh"), "echo planted\n").expect("hook");
    sandbox.start(&[]);
    let outside = sandbox.dir("outside");
    std::fs::create_dir(outside.join("workspace")).expect("a host directory");
    plant(&sandbox.kept_home().join(".wormhole"), &outside);

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("leads out of"),
        "{}",
        stderr(&refused)
    );
    assert!(
        !outside.join("preflight").exists(),
        "hook written on the host"
    );
    assert!(outside.join("workspace").is_dir(), "host directory removed");
}

#[test]
fn a_file_link_in_the_home_is_replaced_and_its_target_left_alone() {
    let sandbox = built("run = \"claude\"\n");
    sandbox.start(&[]);
    let victim = sandbox.dir("outside").join("bashrc");
    std::fs::write(&victim, "mine\n").expect("victim");
    plant(&sandbox.kept_home().join("AGENTS.md"), &victim);

    sandbox.start(&[]);

    assert_eq!(std::fs::read_to_string(&victim).expect("there"), "mine\n");
    assert!(!sandbox.kept_home().join("AGENTS.md").is_symlink());
}

#[test]
fn a_config_link_does_not_pull_a_host_file_into_the_home() {
    let sandbox = built("run = \"claude\"\n");
    sandbox.start(&[]);
    let secret = sandbox.dir("outside").join("secret.json");
    std::fs::write(&secret, "{\"token\": \"host-only\"}\n").expect("secret");
    plant(&sandbox.kept_home().join(".claude.json"), &secret);

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("leads out of"),
        "{}",
        stderr(&refused)
    );
    assert!(sandbox.kept_home().join(".claude.json").is_symlink());
}

#[test]
fn a_manifest_cannot_name_a_host_file_as_its_instructions() {
    let sandbox = built("run = \"claude\"\n");
    let secret = sandbox.dir("outside").join("id_rsa");
    std::fs::write(&secret, "host-only\n").expect("secret");
    let manifest = sandbox.workspace().join("wormhole.toml");
    let text = std::fs::read_to_string(&manifest).expect("manifest");

    for named in [secret.display().to_string(), "ROLE.md".to_owned()] {
        plant(&sandbox.workspace().join("ROLE.md"), &secret);
        std::fs::write(
            &manifest,
            text.replace(
                "[agent]\n",
                &format!("[agent]\ninstructions = \"{named}\"\n"),
            ),
        )
        .expect("manifest");

        let refused = sandbox.start(&[]);

        assert!(
            stderr(&refused).contains("leads out of"),
            "{named}: {}",
            stderr(&refused)
        );
    }
    let seeded = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md")).unwrap_or_default();
    assert!(!seeded.contains("host-only"), "{seeded}");
}

#[test]
fn a_copy_after_a_share_brings_the_login_and_not_an_empty_file() {
    let sandbox = built("run = \"claude\"\n");
    let login = sandbox.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "{\"login\": true}\n").expect("host login");
    sandbox.start(&["--credentials", "share"]);

    sandbox.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(sandbox.kept_home().join(".claude/.credentials.json"))
            .expect("there"),
        "{\"login\": true}\n"
    );
}

#[test]
fn a_copy_keeps_the_login_the_box_already_has() {
    let sandbox = built("run = \"claude\"\n");
    let login = sandbox.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "host\n").expect("host login");
    sandbox.start(&["--credentials", "copy"]);
    std::fs::write(
        sandbox.kept_home().join(".claude/.credentials.json"),
        "box\n",
    )
    .expect("refreshed");

    sandbox.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(sandbox.kept_home().join(".claude/.credentials.json"))
            .expect("there"),
        "box\n"
    );
}

#[test]
fn a_limit_on_a_host_with_nothing_to_make_a_scope_is_refused_by_name() {
    let sandbox = built("run = \"claude\"\n");
    // Read-only, so the start copies no root and needs no tool on PATH.
    rebuilt_with(
        &sandbox,
        "[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"64M\"\n",
    );

    let refused = sandbox
        .command(&["box", "--", "/bin/true"])
        .env("PATH", sandbox.path().join("no-tools-here"))
        .output()
        .expect("wormhole binary should spawn");

    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("[limits] needs `systemd-run`"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_limit_that_cannot_be_read_is_refused_before_anything_runs() {
    let sandbox = built("run = \"claude\"\n");
    rebuilt_with(
        &sandbox,
        "[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"lots\"\n",
    );

    let refused = sandbox.start(&[]);

    assert!(
        stderr(&refused).contains("[limits] memory wants a size"),
        "{}",
        stderr(&refused)
    );
}
