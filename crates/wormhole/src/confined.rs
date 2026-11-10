//! A directory the agent writes, as the host may touch it: by paths that
//! cannot lead out of it.
//!
//! The kernel resolves every path here with `openat2`, so a symlink the
//! agent planted is refused instead of followed onto the host.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use nix::sys::stat::{Mode, mkdirat};

pub(crate) struct Confined {
    dir: OwnedFd,
    resolve: ResolveFlag,
    shown: PathBuf,
}

/// A place in a confined directory: its parent, already resolved, and the
/// one name under it. Nothing done to `path()` follows that last name.
struct Place {
    parent: OwnedFd,
    leaf: OsString,
}

impl Place {
    fn path(&self) -> PathBuf {
        procfd(&self.parent).join(&self.leaf)
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = OsString::from(".");
        name.push(&self.leaf);
        name.push(suffix);
        procfd(&self.parent).join(name)
    }
}

/// A path that names what `fd` holds, for this process, with nothing left
/// to resolve.
pub(crate) fn procfd(fd: &OwnedFd) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

impl Confined {
    /// For a tree read from the host: a symlink that leaves it is refused.
    pub(crate) fn beneath(dir: &Path) -> Result<Self, String> {
        Self::open(dir, ResolveFlag::RESOLVE_BENEATH)
    }

    /// For a root a box will pivot into: symlinks resolve as they will
    /// there, with the directory as `/`.
    pub(crate) fn as_root(dir: &Path) -> Result<Self, String> {
        Self::open(dir, ResolveFlag::RESOLVE_IN_ROOT)
    }

    fn open(dir: &Path, resolve: ResolveFlag) -> Result<Self, String> {
        let how = OpenHow::new().flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC);
        let fd = openat2(nix::fcntl::AT_FDCWD, dir, how)
            .map_err(|e| format!("cannot open {}: {e}", dir.display()))?;
        Ok(Confined {
            dir: fd,
            resolve: resolve | ResolveFlag::RESOLVE_NO_MAGICLINKS,
            shown: dir.to_owned(),
        })
    }

    pub(crate) fn read(&self, rel: impl AsRef<Path>) -> Result<Option<Vec<u8>>, String> {
        let rel = rel.as_ref();
        let fd = match self.resolved(rel, OFlag::O_RDONLY) {
            Ok(fd) => fd,
            Err(Errno::ENOENT) => return Ok(None),
            Err(e) => return Err(self.refusal("read", rel, e)),
        };
        let mut content = Vec::new();
        std::fs::File::from(fd)
            .read_to_end(&mut content)
            .map_err(|e| self.said("read", rel, &e))?;
        Ok(Some(content))
    }

    pub(crate) fn read_text(&self, rel: impl AsRef<Path>) -> Result<Option<String>, String> {
        let rel = rel.as_ref();
        self.read(rel)?
            .map(|bytes| String::from_utf8(bytes).map_err(|e| self.said("read", rel, &e)))
            .transpose()
    }

    /// Replaces the file whole, by rename, so the name never holds half of
    /// it and a link left under that name is replaced, not followed.
    pub(crate) fn write(
        &self,
        rel: impl AsRef<Path>,
        content: &[u8],
        mode: u32,
    ) -> Result<(), String> {
        let rel = rel.as_ref();
        let place = self.place(rel, true)?.expect("made");
        let partial = place.sibling(&format!(".{}.partial", std::process::id()));
        let written = remove_file_if_there(&partial)
            .and_then(|()| {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(mode)
                    .open(&partial)
            })
            .and_then(|mut file| file.write_all(content))
            .and_then(|()| std::fs::rename(&partial, place.path()));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&partial);
            self.said("write", rel, &e)
        })
    }

    /// Puts a symlink at `rel`, in place of whatever was there.
    pub(crate) fn link(&self, rel: impl AsRef<Path>, to: &str) -> Result<(), String> {
        let rel = rel.as_ref();
        let place = self.place(rel, true)?.expect("made");
        remove_tree_if_there(&place.path())
            .and_then(|()| std::os::unix::fs::symlink(to, place.path()))
            .map_err(|e| self.said("link", rel, &e))
    }

    /// Removes a file, a link or a whole tree. Nothing there is not an error.
    pub(crate) fn remove(&self, rel: impl AsRef<Path>) -> Result<(), String> {
        let rel = rel.as_ref();
        match self.place(rel, false)? {
            Some(place) => {
                remove_tree_if_there(&place.path()).map_err(|e| self.said("remove", rel, &e))
            }
            None => Ok(()),
        }
    }

    /// Makes `rel` a directory, with every directory above it.
    pub(crate) fn make_dir(&self, rel: impl AsRef<Path>) -> Result<OwnedFd, String> {
        let rel = rel.as_ref();
        self.dir_at(rel, true)
            .map(|dir| dir.expect("made"))
            .map_err(|e| self.refusal("create", rel, e))
    }

    /// Makes `rel` a file to mount on, unless one is there. A link under
    /// that name is replaced: the mount lands on the name, never on what a
    /// link there points at.
    pub(crate) fn make_file(&self, rel: impl AsRef<Path>) -> Result<OwnedFd, String> {
        let rel = rel.as_ref();
        let place = self.place(rel, true)?.expect("made");
        let path = place.path();
        let made = if path.is_symlink() {
            std::fs::remove_file(&path)
        } else {
            Ok(())
        }
        .and_then(|()| {
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .custom_flags(nix::libc::O_NOFOLLOW)
                .open(&path)
        });
        made.map_err(|e| self.said("create", rel, &e))?;
        self.handle(rel)
    }

    /// What is at `rel` now, mounts included: the thing to mount on, or the
    /// mount just put there.
    pub(crate) fn handle(&self, rel: impl AsRef<Path>) -> Result<OwnedFd, String> {
        let rel = rel.as_ref();
        self.resolved(rel, OFlag::O_PATH)
            .map_err(|e| self.refusal("reach", rel, e))
    }

    /// The directory at `rel`, when there is one.
    pub(crate) fn dir(&self, rel: impl AsRef<Path>) -> Result<Option<OwnedFd>, String> {
        let rel = rel.as_ref();
        self.dir_at(rel, false)
            .map_err(|e| self.refusal("reach", rel, e))
    }

    /// The names in the directory at `rel`, sorted, and whether each is a
    /// plain file.
    pub(crate) fn entries(&self, rel: impl AsRef<Path>) -> Result<Vec<(OsString, bool)>, String> {
        let rel = rel.as_ref();
        let dir = self
            .dir(rel)?
            .ok_or_else(|| self.said("read", rel, &"no such directory"))?;
        let mut entries = std::fs::read_dir(procfd(&dir))
            .and_then(|read| {
                read.map(|entry| {
                    let entry = entry?;
                    Ok((entry.file_name(), entry.file_type()?.is_file()))
                })
                .collect::<std::io::Result<Vec<_>>>()
            })
            .map_err(|e| self.said("read", rel, &e))?;
        entries.sort();
        Ok(entries)
    }

    fn place(&self, rel: &Path, create: bool) -> Result<Option<Place>, String> {
        let leaf = rel.file_name().ok_or_else(|| {
            format!(
                "{} names nothing in {}",
                rel.display(),
                self.shown.display()
            )
        })?;
        let above = rel.parent().unwrap_or(Path::new(""));
        let parent = self
            .dir_at(above, create)
            .map_err(|e| self.refusal("reach", rel, e))?;
        Ok(parent.map(|parent| Place {
            parent,
            leaf: leaf.to_owned(),
        }))
    }

    /// The directory at `rel`. `None` when it is absent and was not to be
    /// made.
    fn dir_at(&self, rel: &Path, create: bool) -> Result<Option<OwnedFd>, Errno> {
        let flags = OFlag::O_PATH | OFlag::O_DIRECTORY;
        let mut at = self.resolved(Path::new("."), flags)?;
        // In a root, `/etc` is the root's own `etc`.
        let rel = match rel.strip_prefix("/") {
            Ok(inside) if self.resolve.contains(ResolveFlag::RESOLVE_IN_ROOT) => inside,
            _ => rel,
        };
        let mut walked = PathBuf::new();
        for part in rel.components() {
            let Component::Normal(name) = part else {
                return Err(Errno::EXDEV);
            };
            if create {
                match mkdirat(&at, name, Mode::from_bits_truncate(0o755)) {
                    Ok(()) | Err(Errno::EEXIST) => {}
                    Err(e) => return Err(e),
                }
            }
            walked.push(name);
            at = match self.resolved(&walked, flags) {
                Ok(fd) => fd,
                Err(Errno::ENOENT) if !create => return Ok(None),
                Err(e) => return Err(e),
            };
        }
        Ok(Some(at))
    }

    fn resolved(&self, rel: &Path, flags: OFlag) -> Result<OwnedFd, Errno> {
        let how = OpenHow::new()
            .flags(flags | OFlag::O_CLOEXEC)
            .resolve(self.resolve);
        openat2(&self.dir, rel, how)
    }

    fn refusal(&self, verb: &str, rel: &Path, errno: Errno) -> String {
        let at = self.shown.join(rel);
        match errno {
            Errno::EXDEV | Errno::ELOOP => format!(
                "cannot {verb} {}: a link there leads out of {}",
                at.display(),
                self.shown.display()
            ),
            other => format!("cannot {verb} {}: {other}", at.display()),
        }
    }

    fn said(&self, verb: &str, rel: &Path, error: &dyn std::fmt::Display) -> String {
        format!("cannot {verb} {}: {error}", self.shown.join(rel).display())
    }
}

fn remove_file_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn remove_tree_if_there(path: &Path) -> std::io::Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct World {
        temp: tempfile::TempDir,
    }

    impl World {
        fn new() -> Self {
            let temp = tempfile::tempdir().expect("temp dir");
            std::fs::create_dir(temp.path().join("home")).expect("home");
            std::fs::create_dir(temp.path().join("outside")).expect("outside");
            World { temp }
        }

        fn home(&self) -> PathBuf {
            self.temp.path().join("home")
        }

        fn outside(&self) -> PathBuf {
            self.temp.path().join("outside")
        }

        fn confined(&self) -> Confined {
            Confined::beneath(&self.home()).expect("opens")
        }

        fn plant(&self, at: &str, to: &Path) {
            std::os::unix::fs::symlink(to, self.home().join(at)).expect("planted");
        }
    }

    #[test]
    fn a_write_makes_the_directories_above_it() {
        let world = World::new();

        world
            .confined()
            .write("a/b/file", b"text", 0o644)
            .expect("written");

        assert_eq!(
            std::fs::read(world.home().join("a/b/file")).expect("there"),
            b"text"
        );
    }

    #[test]
    fn a_write_keeps_the_mode_it_was_given() {
        use std::os::unix::fs::PermissionsExt;
        let world = World::new();

        world
            .confined()
            .write("secret", b"x", 0o600)
            .expect("written");

        let mode = std::fs::metadata(world.home().join("secret"))
            .expect("there")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_write_through_a_planted_directory_link_is_refused() {
        let world = World::new();
        world.plant("dir", &world.outside());

        let refused = world.confined().write("dir/file", b"text", 0o644);

        assert!(refused.expect_err("refused").contains("leads out of"));
        assert!(!world.outside().join("file").exists());
    }

    #[test]
    fn a_write_replaces_a_planted_file_link_and_leaves_its_target() {
        let world = World::new();
        let victim = world.outside().join("victim");
        std::fs::write(&victim, "mine").expect("victim");
        world.plant("file", &victim);

        world
            .confined()
            .write("file", b"text", 0o644)
            .expect("written");

        assert_eq!(std::fs::read(&victim).expect("there"), b"mine");
        assert_eq!(
            std::fs::read(world.home().join("file")).expect("there"),
            b"text"
        );
        assert!(!world.home().join("file").is_symlink());
    }

    #[test]
    fn a_read_through_a_planted_link_is_refused() {
        let world = World::new();
        let secret = world.outside().join("secret");
        std::fs::write(&secret, "token").expect("secret");
        world.plant("config", &secret);

        let refused = world.confined().read("config");

        assert!(refused.expect_err("refused").contains("leads out of"));
    }

    #[test]
    fn a_link_that_stays_inside_is_followed() {
        let world = World::new();
        std::fs::write(world.home().join("real"), "text").expect("real");
        world.plant("alias", Path::new("real"));

        let read = world.confined().read("alias").expect("read");

        assert_eq!(read.as_deref(), Some(b"text".as_slice()));
    }

    #[test]
    fn reading_what_is_not_there_is_none() {
        let world = World::new();

        assert_eq!(world.confined().read("nothing/here").expect("read"), None);
    }

    #[test]
    fn a_remove_through_a_planted_directory_link_is_refused() {
        let world = World::new();
        std::fs::write(world.outside().join("kept"), "mine").expect("kept");
        world.plant("dir", &world.outside());

        let refused = world.confined().remove("dir/kept");

        assert!(refused.expect_err("refused").contains("leads out of"));
        assert!(world.outside().join("kept").exists());
    }

    #[test]
    fn a_remove_takes_a_planted_link_and_leaves_its_target() {
        let world = World::new();
        std::fs::write(world.outside().join("kept"), "mine").expect("kept");
        world.plant("dir", &world.outside());

        world.confined().remove("dir").expect("removed");

        assert!(!world.home().join("dir").is_symlink());
        assert!(world.outside().join("kept").exists());
    }

    #[test]
    fn a_remove_takes_a_whole_tree_and_forgives_nothing_there() {
        let world = World::new();
        let confined = world.confined();
        confined.write("tree/a/b", b"x", 0o644).expect("written");

        confined.remove("tree").expect("removed");
        confined.remove("tree").expect("nothing there");
        confined.remove("never/was").expect("nothing there");

        assert!(!world.home().join("tree").exists());
    }

    #[test]
    fn a_link_replaces_what_was_there() {
        let world = World::new();
        let confined = world.confined();
        confined.write("pointer", b"stale", 0o644).expect("written");

        confined.link("pointer", "../AGENTS.md").expect("linked");

        assert_eq!(
            std::fs::read_link(world.home().join("pointer")).expect("a link"),
            Path::new("../AGENTS.md")
        );
    }

    #[test]
    fn entries_are_sorted_and_say_which_are_plain_files() {
        let world = World::new();
        let confined = world.confined();
        confined.write("rules/b.md", b"b", 0o644).expect("written");
        confined.write("rules/a.md", b"a", 0o644).expect("written");
        confined
            .write("rules/sub/c.md", b"c", 0o644)
            .expect("written");

        let entries = confined.entries("rules").expect("listed");

        assert_eq!(
            entries,
            [
                (OsString::from("a.md"), true),
                (OsString::from("b.md"), true),
                (OsString::from("sub"), false),
            ]
        );
    }

    #[test]
    fn a_path_that_climbs_is_refused() {
        let world = World::new();

        let refused = world.confined().write("../outside/file", b"x", 0o644);

        assert!(refused.is_err());
        assert!(!world.outside().join("file").exists());
    }

    #[test]
    fn a_file_to_mount_on_is_made_once_and_keeps_what_it_held() {
        let world = World::new();
        let confined = world.confined();
        confined
            .write("etc/hosts", b"kept", 0o644)
            .expect("written");

        confined.make_file("etc/hosts").expect("there");
        confined.make_file("etc/new").expect("made");

        assert_eq!(
            std::fs::read(world.home().join("etc/hosts")).expect("there"),
            b"kept"
        );
        assert!(world.home().join("etc/new").is_file());
    }

    #[test]
    fn a_file_to_mount_on_replaces_a_planted_link_and_leaves_its_target() {
        let world = World::new();
        world.plant("login", &world.outside().join("victim"));

        world.confined().make_file("login").expect("made");

        assert!(world.home().join("login").is_file());
        assert!(!world.home().join("login").is_symlink());
        assert!(!world.outside().join("victim").exists());
    }

    #[test]
    fn an_absolute_path_is_refused_beneath_and_taken_inside_a_root() {
        let world = World::new();
        let secret = world.outside().join("secret");
        std::fs::write(&secret, "token").expect("secret");

        assert!(world.confined().read(&secret).is_err());
        assert!(world.confined().write(&secret, b"x", 0o644).is_err());

        let root = Confined::as_root(&world.home()).expect("opens");
        root.write("/etc/hosts", b"x", 0o644).expect("written");
        assert!(world.home().join("etc/hosts").is_file());
        assert_eq!(
            root.read("/etc/hosts").expect("read").as_deref(),
            Some(b"x".as_slice())
        );
        assert_eq!(std::fs::read(&secret).expect("there"), b"token");
    }

    #[test]
    fn a_root_resolves_an_absolute_link_inside_itself() {
        let world = World::new();
        std::fs::create_dir(world.home().join("real")).expect("real");
        world.plant("etc", Path::new("/real"));
        let root = Confined::as_root(&world.home()).expect("opens");

        root.write("etc/hosts", b"x", 0o644).expect("written");

        assert!(world.home().join("real/hosts").is_file());
    }
}
