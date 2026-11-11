//! `wormhole build` end to end against a `file://` tarball, so it needs no
//! network and no namespaces.

use std::path::Path;

use wormhole_core::paths;

mod common;
use common::sandbox::{Base, Sandbox, hold, recipe_digest, stderr, stdout, write_manifest};
use common::{one_image, rootfs_tarball};

/// Writes a file and returns the path a `file://` URL names it by.
fn a_file_holding(dir: &Path, name: &str, content: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("artifact written");
    path.display().to_string()
}

#[test]
fn build_fetches_verifies_and_extracts_the_rootfs() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(sandbox.workspace(), &base, "");

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    let stdout = stdout(&output);
    assert!(
        stdout.contains("fetching file://"),
        "the build must say what it fetches:\n{stdout}"
    );

    let unpacked = sandbox.data().join("wormhole/bases").join(base.sha256());
    assert_eq!(
        std::fs::read_to_string(unpacked.join("bin/hello")).expect("extracted file"),
        "#!/bin/sh\necho hi\n"
    );
    assert!(
        !unpacked.join("rootfs.tar").exists(),
        "tarball was left behind"
    );
    assert!(
        one_image(sandbox.data()).join("bin/hello").exists(),
        "image has no rootfs"
    );
}

/// The box's exit status is ignored: the image is built on the host before
/// any namespace.
#[test]
fn a_box_with_no_image_builds_one_instead_of_refusing() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");

    let output = sandbox.start(&[]);

    let stdout = stdout(&output);
    assert!(
        stdout.contains("no image for this manifest yet"),
        "{stdout}"
    );
    assert!(
        one_image(sandbox.data()).join("bin/hello").exists(),
        "the box refused instead of building:\n{}",
        stderr(&output)
    );
}

#[test]
fn a_second_build_waits_for_the_one_already_running() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &sandbox.rootfs(), "");
    let recipe = recipe_digest(sandbox.workspace());
    let held = hold(&paths::build_lock(sandbox.data(), &recipe));

    let mut child = sandbox
        .command(&["build"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("wormhole binary should spawn");

    // Blocks until the build says it is waiting. The read ends when the child
    // exits, so a build that never waits fails rather than hangs.
    let mut reader = std::io::BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut line = String::new();
    let mut waited = false;
    while std::io::BufRead::read_line(&mut reader, &mut line).unwrap_or(0) > 0 {
        if line.contains("waiting") {
            waited = true;
            break;
        }
        line.clear();
    }
    assert!(waited, "the second build did not wait for the first");
    assert!(
        !sandbox
            .data()
            .join("wormhole/images")
            .join(&recipe)
            .is_dir(),
        "the second build finished while the first held the claim"
    );

    drop(held);
    // Drained before the wait: the pipe stays open to the end, so the freed
    // build is never killed by writing into a closed one.
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut reader, &mut rest).expect("the rest of the build");
    assert!(child.wait().expect("child").success(), "{rest}");
    assert!(one_image(sandbox.data()).join("bin/hello").exists());
}

#[test]
fn a_second_build_reuses_the_image() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(sandbox.workspace(), &base, "");

    assert!(sandbox.build().status.success());
    let marker = sandbox
        .data()
        .join("wormhole/bases")
        .join(base.sha256())
        .join("reused-proof");
    std::fs::write(&marker, "kept").expect("marker written");

    assert!(sandbox.build().status.success());
    assert!(marker.exists(), "the image was rebuilt instead of reused");
}

#[test]
fn a_wrong_digest_refuses_and_leaves_no_image() {
    let sandbox = Sandbox::new();
    let (tarball, _) = rootfs_tarball(sandbox.path());
    let wrong = "0".repeat(64);
    write_manifest(sandbox.workspace(), &Base::file(&tarball, &wrong), "");

    let output = sandbox.build();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("digest does not match"),
        "{}",
        stderr(&output)
    );
    assert!(!sandbox.data().join("wormhole/bases").join(&wrong).is_dir());
}

#[test]
fn a_wrong_artifact_digest_refuses_and_leaves_no_image() {
    let sandbox = Sandbox::new();
    let artifact = a_file_holding(sandbox.path(), "tool", "the real bytes");
    let wrong = "0".repeat(64);
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        &format!(
            "build = [\"true\"]\n[[image.artifact]]\nurl = \"file://{artifact}\"\nsha256 = \"{wrong}\"\ninto = \"/tmp/tool\"\n"
        ),
    );

    let output = sandbox.build();
    assert!(!output.status.success());
    let stderr = stderr(&output);
    assert!(stderr.contains("digest does not match"), "{stderr}");
    assert!(!sandbox.data().join("wormhole/images").is_dir(), "{stderr}");
}

#[test]
fn a_missing_manifest_says_so() {
    let sandbox = Sandbox::new();
    let output = sandbox.build();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("wormhole.toml"),
        "{}",
        stderr(&output)
    );
}
