//! A base tarball's own `/dev` is never extracted, however the archive
//! spells its paths: device nodes cannot be made without privilege, and a
//! box mounts its own `/dev`.

use std::path::Path;
use std::process::Command;

mod common;

/// A rootfs tarball whose members are spelled `<prefix>bin/hello` and
/// `<prefix>dev/node`, and its digest.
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
        let temp = tempfile::tempdir().expect("temp dir");
        let (url, digest) = tarball(temp.path(), members);
        let workspace = temp.path().join("workspace");
        let data = temp.path().join("data");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(
            workspace.join("wormhole.toml"),
            format!(
                "version = {}\n[image]\nbase = \"file://{url}\"\nbase_sha256 = \"{digest}\"\n",
                wormhole_core::manifest::VERSION
            ),
        )
        .expect("manifest");

        let built = common::build_in(&workspace, &data);

        assert!(
            built.status.success(),
            "{members:?}: {}",
            common::said(&built)
        );
        let base = data.join("wormhole/bases").join(&digest);
        assert!(base.join("bin/hello").is_file(), "{members:?}");
        assert!(base.join("usr/share/dev/kept").is_file(), "{members:?}");
        assert!(!base.join("dev/node").exists(), "{members:?} kept /dev");
    }
}
