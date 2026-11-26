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

/// Arch's bootstrap tarball keeps its root one folder down.
#[test]
fn a_rootfs_inside_arch_s_bootstrap_folder_is_that_folder() {
    let sandbox = Sandbox::new();
    let dir = sandbox.path().join("bootstrap");
    let content = dir.join("content");
    let wrapper = content.join(format!("root.{}", std::env::consts::ARCH));
    std::fs::create_dir_all(wrapper.join("bin")).expect("rootfs layout");
    std::fs::write(wrapper.join("bin/hello"), "hi\n").expect("rootfs file");
    // Beside the root, as in the real one.
    std::fs::write(content.join("version"), "2026.11.01\n").expect("version");
    std::fs::write(content.join("pkglist.x86_64.txt"), "base 3-3\n").expect("pkglist");
    let (tarball, sha256) = common::tarball_of(&dir, &content);
    write_manifest(sandbox.workspace(), &Base::file(&tarball, &sha256), "");

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        one_image(sandbox.data()).join("bin/hello").exists(),
        "the image root is not the bootstrap's root"
    );
}

/// A link is never followed out of the tarball: one named like the folder
/// stays a link inside the rootfs.
#[test]
fn a_link_named_like_the_bootstrap_folder_is_not_the_root() {
    let sandbox = Sandbox::new();
    let dir = sandbox.path().join("bootstrap");
    let content = dir.join("content");
    std::fs::create_dir_all(&content).expect("rootfs layout");
    std::os::unix::fs::symlink(
        "/",
        content.join(format!("root.{}", std::env::consts::ARCH)),
    )
    .expect("link");
    let (tarball, sha256) = common::tarball_of(&dir, &content);
    write_manifest(sandbox.workspace(), &Base::file(&tarball, &sha256), "");

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    let base = sandbox.data().join("wormhole/bases").join(&sha256);
    assert!(
        base.symlink_metadata().expect("base").is_dir(),
        "the base is the link itself"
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

/// Arch's bootstrap lists files of a read-only directory after other
/// members, so its mode must wait until everything is out.
#[test]
fn a_read_only_directory_whose_files_come_later_still_fills() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new();
    let dir = sandbox.path().join("unordered");
    let content = dir.join("content");
    std::fs::create_dir_all(content.join("etc/cadir")).expect("rootfs layout");
    std::fs::write(content.join("etc/cadir/ca.pem"), "x").expect("rootfs file");
    std::fs::write(content.join("etc/other"), "y").expect("rootfs file");
    let locked = std::fs::Permissions::from_mode(0o555);
    std::fs::set_permissions(content.join("etc/cadir"), locked).expect("locked");
    let tarball = dir.join("rootfs.tar");
    let made = std::process::Command::new("tar")
        .args(["--create", "--no-recursion", "--file"])
        .arg(&tarball)
        .arg("--directory")
        .arg(&content)
        .args(["etc", "etc/cadir", "etc/other", "etc/cadir/ca.pem"])
        .status()
        .expect("tar should run");
    assert!(made.success());
    let sha256 = wormhole_core::sha256_hex(&std::fs::read(&tarball).expect("tarball"));
    let open = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(content.join("etc/cadir"), open).expect("unlocked");
    write_manifest(
        sandbox.workspace(),
        &Base::file(&tarball.display().to_string(), &sha256),
        "",
    );

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(one_image(sandbox.data()).join("etc/cadir/ca.pem").exists());
}

/// Arch ships `dbus-daemon-launch-helper` as `---s--x---`: root reads it,
/// its owner here could not, and every image copy would stop at it.
#[test]
fn a_file_its_owner_could_not_read_is_copied_into_the_image() {
    let sandbox = Sandbox::new();
    let dir = sandbox.path().join("locked");
    let content = dir.join("content");
    std::fs::create_dir_all(content.join("usr/lib")).expect("rootfs layout");
    std::fs::write(content.join("usr/lib/helper"), "x").expect("rootfs file");
    let tarball = dir.join("rootfs.tar");
    let tar = |mode: &str, member: &str| {
        let made = std::process::Command::new("tar")
            .arg(mode)
            .arg("--file")
            .arg(&tarball)
            .arg("--directory")
            .arg(&content)
            .args(["--no-recursion", "--mode=a-r"])
            .arg(member)
            .status()
            .expect("tar should run");
        assert!(made.success());
    };
    tar("--create", "usr");
    tar("--append", "usr/lib");
    tar("--append", "usr/lib/helper");
    let sha256 = wormhole_core::sha256_hex(&std::fs::read(&tarball).expect("tarball"));
    write_manifest(
        sandbox.workspace(),
        &Base::file(&tarball.display().to_string(), &sha256),
        "",
    );

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        std::fs::read_to_string(one_image(sandbox.data()).join("usr/lib/helper"))
            .expect("readable in the image"),
        "x"
    );
}

/// The archive is one server and drops a transfer now and then; the base
/// is 128 MB, so one dropped connection must not end the build.
#[test]
fn a_dropped_download_is_fetched_again() {
    use std::io::{Read, Write};
    let sandbox = Sandbox::new();
    let (tarball, sha256) = rootfs_tarball(sandbox.path());
    let body = std::fs::read(&tarball).expect("tarball");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for (served, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            if served == 0 {
                continue; // dropped before a byte of the answer
            }
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let head = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    let url = format!("http://127.0.0.1:{port}/rootfs.tar.gz");
    write_manifest(sandbox.workspace(), &Base::url(&url, &sha256), "");

    let output = sandbox.build();
    assert!(output.status.success(), "{}", stderr(&output));
}

/// A base that is not there stays so: no try after the first.
#[test]
fn a_base_that_is_not_there_fails_at_once() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("gone"), "");

    let started = std::time::Instant::now();
    let output = sandbox.build();

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("gone.tar.gz"),
        "{}",
        stderr(&output)
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "took {:?}",
        started.elapsed()
    );
}
