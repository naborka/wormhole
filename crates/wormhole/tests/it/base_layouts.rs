//! A base tarball's own `/dev` is never extracted, however the archive
//! spells its paths: device nodes cannot be made without privilege, and a
//! box mounts its own `/dev`.

use std::path::Path;
use std::process::Command;

use crate::common::sandbox::{Base, Sandbox, write_manifest};

/// A rootfs tarball of `bin`, `dev` and `usr`, and its digest. `members` is
/// what `tar` is told to add: `.` spells every path with a leading `./`.
fn tarball(dir: &Path, members: &[&str]) -> (String, String) {
    let content = dir.join("content");
    for name in ["bin", "dev", "usr/share/dev"] {
        std::fs::create_dir_all(content.join(name)).expect("layout");
    }
    std::fs::write(content.join("bin/hello"), "hi\n").expect("file");
    std::fs::write(content.join("dev/node"), "a device, in spirit\n").expect("file");
    std::fs::write(content.join("usr/share/dev/kept"), "not /dev\n").expect("file");
    let tarball = dir.join("rootfs.tar.gz");
    let made = Command::new("tar")
        .args(["--create", "--gzip", "--file"])
        .arg(&tarball)
        .arg("--directory")
        .arg(&content)
        .args(members)
        .status()
        .expect("tar should run");
    assert!(made.success());
    let bytes = std::fs::read(&tarball).expect("tarball");
    (
        tarball.display().to_string(),
        wormhole_core::sha256_hex(&bytes),
    )
}

#[test]
fn the_archives_dev_is_skipped_with_or_without_a_leading_dot() {
    for members in [&["."][..], &["bin", "dev", "usr"]] {
        let host = Sandbox::new();
        let (path, digest) = tarball(host.path(), members);
        write_manifest(host.workspace(), &Base::file(&path, &digest), "");

        let built = host.build();

        assert!(
            built.status.success(),
            "{members:?}: {}",
            crate::common::said(&built)
        );
        let base = host.data().join("wormhole/bases").join(&digest);
        assert!(base.join("bin/hello").is_file(), "{members:?}");
        assert!(base.join("usr/share/dev/kept").is_file(), "{members:?}");
        assert!(!base.join("dev/node").exists(), "{members:?} kept /dev");
    }
}
