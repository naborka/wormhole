//! What a start writes into a kept home, when the home is hostile: the
//! agent owns it, so a link left there must never lead a start onto the
//! host. Seeding happens before any namespace, so these run anywhere and
//! the box's own exit status is ignored.

use std::path::{Path, PathBuf};
use std::process::Output;

mod common;
use common::{build_in, rootfs_tarball};

struct World {
    temp: tempfile::TempDir,
    workspace: PathBuf,
    data: PathBuf,
}

impl World {
    fn new(agent: &str) -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let (url, digest) = rootfs_tarball(temp.path());
        let workspace = temp.path().join("workspace");
        let data = temp.path().join("data");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::create_dir_all(temp.path().join("host/.claude")).expect("host home");
        let version = wormhole_core::manifest::VERSION;
        std::fs::write(
            workspace.join("wormhole.toml"),
            format!(
                "version = {version}\n[agent]\n{agent}\
                 [image]\nbase = \"file://{url}\"\nbase_sha256 = \"{digest}\"\n"
            ),
        )
        .expect("manifest");
        std::fs::write(workspace.join("hook.sh"), "echo planted\n").expect("hook");
        assert!(build_in(&workspace, &data).status.success());
        World {
            temp,
            workspace,
            data,
        }
    }

    fn start(&self, args: &[&str]) -> Output {
        common::binary()
            .arg("box")
            .args(args)
            .args(["--", "/bin/true"])
            .current_dir(&self.workspace)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", self.temp.path().join("config"))
            .env("HOME", self.host_home())
            .output()
            .expect("wormhole should spawn")
    }

    fn host_home(&self) -> PathBuf {
        self.temp.path().join("host")
    }

    fn home(&self) -> PathBuf {
        std::fs::read_dir(self.data.join("wormhole/homes"))
            .expect("homes dir")
            .next()
            .expect("one kept home")
            .expect("entry")
            .path()
    }

    fn outside(&self, name: &str) -> PathBuf {
        let dir = self.temp.path().join(name);
        std::fs::create_dir_all(&dir).expect("outside dir");
        dir
    }
}

fn plant(link: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(link);
    let _ = std::fs::remove_file(link);
    std::os::unix::fs::symlink(to, link).expect("planted");
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_directory_link_in_the_home_does_not_lead_a_start_onto_the_host() {
    let world = World::new("run = \"claude\"\npreflight = \"hook.sh\"\n");
    world.start(&[]);
    let outside = world.outside("outside");
    std::fs::create_dir(outside.join("workspace")).expect("a host directory");
    plant(&world.home().join(".wormhole"), &outside);

    let refused = world.start(&[]);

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
    let world = World::new("run = \"claude\"\n");
    world.start(&[]);
    let victim = world.outside("outside").join("bashrc");
    std::fs::write(&victim, "mine\n").expect("victim");
    plant(&world.home().join("AGENTS.md"), &victim);

    world.start(&[]);

    assert_eq!(std::fs::read_to_string(&victim).expect("there"), "mine\n");
    assert!(!world.home().join("AGENTS.md").is_symlink());
}

#[test]
fn a_config_link_does_not_pull_a_host_file_into_the_home() {
    let world = World::new("run = \"claude\"\n");
    world.start(&[]);
    let secret = world.outside("outside").join("secret.json");
    std::fs::write(&secret, "{\"token\": \"host-only\"}\n").expect("secret");
    plant(&world.home().join(".claude.json"), &secret);

    let refused = world.start(&[]);

    assert!(
        stderr(&refused).contains("leads out of"),
        "{}",
        stderr(&refused)
    );
    assert!(world.home().join(".claude.json").is_symlink());
}

#[test]
fn a_manifest_cannot_name_a_host_file_as_its_instructions() {
    let world = World::new("run = \"claude\"\n");
    let secret = world.outside("outside").join("id_rsa");
    std::fs::write(&secret, "host-only\n").expect("secret");
    let manifest = world.workspace.join("wormhole.toml");
    let text = std::fs::read_to_string(&manifest).expect("manifest");

    for named in [secret.display().to_string(), "ROLE.md".to_owned()] {
        plant(&world.workspace.join("ROLE.md"), &secret);
        std::fs::write(
            &manifest,
            text.replace(
                "[agent]\n",
                &format!("[agent]\ninstructions = \"{named}\"\n"),
            ),
        )
        .expect("manifest");

        let refused = world.start(&[]);

        assert!(
            stderr(&refused).contains("leads out of"),
            "{named}: {}",
            stderr(&refused)
        );
    }
    let seeded = std::fs::read_to_string(world.home().join("AGENTS.md")).unwrap_or_default();
    assert!(!seeded.contains("host-only"), "{seeded}");
}

#[test]
fn a_copy_after_a_share_brings_the_login_and_not_an_empty_file() {
    let world = World::new("run = \"claude\"\n");
    let login = world.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "{\"login\": true}\n").expect("host login");
    world.start(&["--credentials", "share"]);

    world.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(world.home().join(".claude/.credentials.json")).expect("there"),
        "{\"login\": true}\n"
    );
}

#[test]
fn a_copy_keeps_the_login_the_box_already_has() {
    let world = World::new("run = \"claude\"\n");
    let login = world.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "host\n").expect("host login");
    world.start(&["--credentials", "copy"]);
    std::fs::write(world.home().join(".claude/.credentials.json"), "box\n").expect("refreshed");

    world.start(&["--credentials", "copy"]);

    assert_eq!(
        std::fs::read_to_string(world.home().join(".claude/.credentials.json")).expect("there"),
        "box\n"
    );
}

#[test]
fn a_limit_on_a_host_with_nothing_to_make_a_scope_is_refused_by_name() {
    let world = World::new("run = \"claude\"\n");
    let manifest = world.workspace.join("wormhole.toml");
    let mut text = std::fs::read_to_string(&manifest).expect("manifest");
    // Read-only, so the start copies no root and needs no tool on PATH.
    text.push_str("[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"64M\"\n");
    std::fs::write(&manifest, text).expect("manifest");
    assert!(build_in(&world.workspace, &world.data).status.success());

    let refused = common::binary()
        .args(["box", "--", "/bin/true"])
        .current_dir(&world.workspace)
        .env("XDG_DATA_HOME", &world.data)
        .env("XDG_CONFIG_HOME", world.temp.path().join("config"))
        .env("HOME", world.host_home())
        .env("PATH", world.temp.path().join("no-tools-here"))
        .output()
        .expect("wormhole should spawn");

    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("[limits] needs `systemd-run`"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_limit_that_cannot_be_read_is_refused_before_anything_runs() {
    let world = World::new("run = \"claude\"\n");
    let manifest = world.workspace.join("wormhole.toml");
    let mut text = std::fs::read_to_string(&manifest).expect("manifest");
    text.push_str("[runtime]\nrootfs = \"readonly\"\n[limits]\nmemory = \"lots\"\n");
    std::fs::write(&manifest, text).expect("manifest");
    assert!(build_in(&world.workspace, &world.data).status.success());

    let refused = world.start(&[]);

    assert!(
        stderr(&refused).contains("[limits] memory wants a size"),
        "{}",
        stderr(&refused)
    );
}
