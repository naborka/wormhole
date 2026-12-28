//! One test's own host: a workspace, a data home, a config home and a host
//! home under one temporary directory, what a test puts in them, and the
//! one way it runs wormhole against them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use nix::fcntl::{Flock, FlockArg};
use wormhole_core::{home, manifest, paths, recipe, registry, source};

use super::{a_dir, a_record, binary, keep_box, kept_record, rootfs_tarball};

/// What a box says when it has got past its claim and reached the image.
pub const REACHED_THE_IMAGE: &str = "no image for this manifest yet";

pub const RUNS_CLAUDE: &str = "[agent]\nrun = \"claude\"\n";

pub struct Sandbox {
    root: PathBuf,
    workspace: PathBuf,
    data: PathBuf,
    config: PathBuf,
    host: PathBuf,
    /// The locks of the boxes `register` plays running, held as long as the sandbox.
    running: std::cell::RefCell<Vec<Flock<std::fs::File>>>,
    _temp: tempfile::TempDir,
}

impl Sandbox {
    /// The workspace is named `workspace`, so its boxes' keys start with that.
    /// The config home is not made. The host home holds an empty `.claude`:
    /// a host with no login.
    pub fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path().canonicalize().expect("canonical temp dir");
        let host = root.join("host");
        std::fs::create_dir_all(host.join(".claude")).expect("host home");
        Sandbox {
            workspace: a_dir(&root, "workspace"),
            data: root.join("data"),
            config: root.join("config"),
            host,
            root,
            running: std::cell::RefCell::default(),
            _temp: temp,
        }
    }

    /// The directory everything else is under.
    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn data(&self) -> &Path {
        &self.data
    }

    pub fn config(&self) -> &Path {
        &self.config
    }

    pub fn host_home(&self) -> &Path {
        &self.host
    }

    /// A directory beside the workspace, made and canonical.
    pub fn dir(&self, name: &str) -> PathBuf {
        a_dir(&self.root, name)
    }

    /// `wormhole <args>` in the workspace, not yet run. Every recipe the
    /// sandbox holds is approved first, as a person at a terminal would
    /// have: most tests are not about approval.
    pub fn command(&self, args: &[&str]) -> Command {
        approve_under(&self.root, &self.data);
        self.command_unapproved(args)
    }

    /// The same, with nothing approved on the way.
    pub fn command_unapproved(&self, args: &[&str]) -> Command {
        let mut command = binary();
        command
            .args(args)
            .current_dir(&self.workspace)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("HOME", &self.host);
        command
    }

    pub fn wormhole(&self, args: &[&str]) -> Output {
        self.command(args)
            .output()
            .expect("wormhole binary should spawn")
    }

    pub fn build(&self) -> Output {
        self.wormhole(&["build"])
    }

    /// `wormhole box <args> -- /bin/true`. What a start writes on the host
    /// comes before any namespace, so it is there even where the box cannot
    /// run.
    pub fn start(&self, args: &[&str]) -> Output {
        self.command(&["box"])
            .args(args)
            .args(["--", "/bin/true"])
            .output()
            .expect("wormhole binary should spawn")
    }

    /// A base a build can fetch: the smallest rootfs, as a tarball here.
    pub fn rootfs(&self) -> Base {
        let (tarball, sha256) = rootfs_tarball(&self.root);
        Base::file(&tarball, &sha256)
    }

    /// Every kept home, in name order.
    pub fn homes(&self) -> Vec<PathBuf> {
        let mut homes: Vec<PathBuf> = std::fs::read_dir(self.data.join("wormhole/homes"))
            .expect("homes dir")
            .map(|entry| entry.expect("entry").path())
            .collect();
        homes.sort();
        homes
    }

    /// The one kept home.
    pub fn kept_home(&self) -> PathBuf {
        let mut homes = self.homes();
        assert_eq!(homes.len(), 1, "{homes:?}");
        homes.pop().expect("one kept home")
    }

    /// The record the host keeps for the box living in `home`.
    pub fn record_of(&self, home: &Path) -> home::Record {
        kept_record(&self.data, home)
    }

    /// The id wormhole gives the nth box made in the workspace.
    pub fn box_id(&self, ordinal: u32) -> String {
        paths::box_id(&self.workspace, ordinal)
    }

    /// Keeps a box as wormhole would have left it. Returns its home.
    pub fn keep(&self, record: &home::Record) -> PathBuf {
        keep_box(&self.data, record)
    }

    /// The workspace's first box, kept: its id and its home.
    pub fn a_box(&self, alias: Option<&str>) -> (String, PathBuf) {
        let id = self.box_id(0);
        let home = self.keep(&a_record(&self.workspace, &id, alias));
        (id, home)
    }

    /// A box of `role`, kept as having last run in `ran_in`: its id and home.
    pub fn a_role_box(&self, ran_in: &Path, role: &Path) -> (String, PathBuf) {
        let id = paths::box_id(ran_in, 0);
        let mut record = a_record(ran_in, &id, None);
        record.role = Some(role.display().to_string());
        record.source = Some(source::dir_source(role));
        let home = self.keep(&record);
        (id, home)
    }

    /// What a running box leaves in the registry. Returns its directory.
    /// A box running, as its `wormhole box` leaves it: the entry, and the
    /// lock held.
    pub fn register(&self, entry: &registry::Entry) -> PathBuf {
        let dir = self.register_unlocked(entry);
        self.hold_box(&dir);
        dir
    }

    /// Holds a box directory's lock, as its `wormhole box` would.
    pub fn hold_box(&self, box_dir: &Path) {
        self.running
            .borrow_mut()
            .push(hold(&paths::box_lock(box_dir)));
    }

    /// What a box that died without its cleanup leaves: the entry, its lock free.
    pub fn register_unlocked(&self, entry: &registry::Entry) -> PathBuf {
        let dir = paths::box_dir(&self.data, entry.pid);
        std::fs::create_dir_all(&dir).expect("box dir");
        std::fs::write(
            dir.join("box.toml"),
            registry::to_toml(entry).expect("an entry"),
        )
        .expect("entry written");
        dir
    }

    /// The pointer `role add` writes for a role pinned to a commit.
    pub fn pointer(&self, name: &str, url: &str, sha: &str) {
        let role = paths::role_dir(&self.config, name);
        std::fs::create_dir_all(&role).expect("role dir");
        let text = source::to_toml(&source::Source {
            url: url.to_owned(),
            sha: sha.to_owned(),
        })
        .expect("a pointer");
        std::fs::write(role.join(source::POINTER), text).expect("pointer written");
    }
}

/// Approves every `wormhole.toml` under `root`, and the files it names,
/// as they now read, into the data home at `data`, which is not walked.
pub fn approve_under(root: &Path, data: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == data {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            approve_under(&path, data);
        } else if kind.is_file() && entry.file_name() == "wormhole.toml" {
            let text = std::fs::read_to_string(&path).expect("manifest");
            let place = path.canonicalize().expect("canonical manifest");
            let approval = paths::recipe_approval(data, &place, &text);
            std::fs::create_dir_all(approval.parent().expect("approvals dir")).expect("dir");
            std::fs::write(approval, path.display().to_string()).expect("approval");
            let Ok(manifest) = manifest::parse(&text) else {
                continue;
            };
            let dir = path.parent().expect("manifest directory");
            let mut named: Vec<PathBuf> = Vec::new();
            for relative in [
                manifest.agent.instructions.as_deref(),
                manifest.agent.preflight.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                named.push(dir.join(relative));
            }
            let mut rules_dir_approval = None;
            if let Some(rules) = manifest.agent.rules.as_deref() {
                let dir = dir.join(rules);
                let mut entries: Vec<_> = std::fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                    .collect();
                entries.sort_by_key(|entry| entry.file_name());
                let mut listing = Vec::new();
                for rule in &entries {
                    listing.extend_from_slice(rule.file_name().as_encoded_bytes());
                    listing.push(0);
                    named.push(rule.path());
                }
                if let Ok(place) = dir.canonicalize() {
                    rules_dir_approval = Some((place, listing));
                }
            }
            let mut all = named
                .into_iter()
                .filter_map(|file| {
                    let bytes = std::fs::read(&file).ok()?;
                    let place = file.canonicalize().ok()?;
                    Some((place, bytes))
                })
                .collect::<Vec<_>>();
            if let Some(entry) = rules_dir_approval {
                all.push(entry);
            }
            for (place, bytes) in all {
                let approval = paths::file_approval(data, &place, &bytes);
                std::fs::create_dir_all(approval.parent().expect("approvals dir")).expect("dir");
                std::fs::write(approval, place.display().to_string()).expect("approval");
            }
        }
    }
}

/// What `[image]` names as its base: a URL, and the digest it is held to.
pub struct Base {
    url: String,
    sha256: String,
}

impl Base {
    /// A tarball on this disk.
    pub fn file(path: &str, sha256: &str) -> Self {
        Base {
            url: format!("file://{path}"),
            sha256: sha256.to_owned(),
        }
    }

    /// A base no fetch can reach: a start that gets to its image stops there,
    /// off the network. `name` is in the URL the failure prints.
    pub fn nowhere(name: &str) -> Self {
        Base::file(&format!("/nothing/{name}.tar.gz"), &"0".repeat(64))
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// A manifest of that base. `rest` follows the `[image]` keys: more of
/// them first, then tables of their own.
pub fn a_manifest(base: &Base, rest: &str) -> String {
    format!(
        "version = {}\n[image]\nbase = \"{}\"\nbase_sha256 = \"{}\"\n{rest}",
        manifest::VERSION,
        base.url,
        base.sha256
    )
}

/// Writes that manifest into `dir`, made if missing. Returns `dir`
/// canonical, which is how a box records a role kept in a directory.
pub fn write_manifest(dir: &Path, base: &Base, rest: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("manifest dir");
    std::fs::write(dir.join("wormhole.toml"), a_manifest(base, rest)).expect("manifest written");
    dir.canonicalize().expect("canonical manifest dir")
}

/// The digest an image built from `dir`'s manifest is kept under.
pub fn recipe_digest(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join("wormhole.toml")).expect("manifest");
    recipe::digest(&manifest::parse(&text).expect("a valid manifest").image)
}

/// A registry entry with placeholder fields. A test sets what it is about.
pub fn an_entry(pid: u32, workspace: &Path, box_id: &str) -> registry::Entry {
    registry::Entry {
        pid,
        box_id: box_id.to_owned(),
        key: None,
        workspace: workspace.to_owned(),
        image: "/data/img".to_owned(),
        agent: None,
        name: None,
        alias: None,
        started_unix: 1,
    }
}

/// Takes a claim the way a running box or a build holds it. What the file
/// already says is left as it was.
pub fn hold(lock: &Path) -> Flock<std::fs::File> {
    std::fs::create_dir_all(lock.parent().expect("locks dir")).expect("locks dir");
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)
        .expect("lock file");
    Flock::lock(file, FlockArg::LockExclusiveNonblock)
        .map_err(|(_, errno)| errno)
        .expect("nothing else holds the claim")
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
