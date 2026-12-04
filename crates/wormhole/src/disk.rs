//! Reads what a tree holds on disk, through descriptors only: an agent
//! renaming the folders of its home mid-scan cannot turn the walk outside
//! it. Extents come from `FS_IOC_FIEMAP`, as `btrfs filesystem du` reads
//! them, so a reflinked copy is told apart from its source. Sizes are
//! before compression: nothing unprivileged reads that.

use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd as _, OwnedFd};
use std::path::Path;

use nix::dir::{Dir, Type};
use nix::fcntl::{AT_FDCWD, AtFlags, OFlag, openat};
use nix::libc;
use nix::sys::stat::{FileStat, Mode, SFlag, fstat, fstatat};
use wormhole_core::footprint::{Extent, Footprint, Inode, Space, Tree};

/// Bytes only the tree at `path` holds: what removing it gives back. What
/// it shares is counted in `footprint`.
pub(crate) fn own(footprint: &mut Footprint, path: &Path) -> u64 {
    let mut tree = footprint.tree();
    match openat(AT_FDCWD, path, OPEN, Mode::empty()) {
        Ok(top) => walk(&mut tree, top),
        Err(_) => tree.blocks(blocks_at(AT_FDCWD, path)),
    }
    tree.own()
}

/// Never follows a link, never waits on a pipe, never takes a terminal.
const OPEN: OFlag = OFlag::O_RDONLY
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_NONBLOCK)
    .union(OFlag::O_NOCTTY)
    .union(OFlag::O_CLOEXEC);

type Names = Vec<(CString, Option<Type>)>;

/// Depth first, one open folder per level: a deep tree costs descriptors,
/// a wide one only names.
fn walk(tree: &mut Tree<'_>, top: OwnedFd) {
    let mut open: Vec<(OwnedFd, Names)> = Vec::new();
    visit(tree, top, &mut open);
    while let Some((dir, names)) = open.last_mut() {
        let Some((name, kind)) = names.pop() else {
            open.pop();
            continue;
        };
        // Anything else is never opened: a device could act on an open.
        let child = match kind {
            Some(Type::Directory | Type::File) | None => {
                openat(dir.as_fd(), name.as_c_str(), OPEN, Mode::empty()).ok()
            }
            Some(_) => None,
        };
        match child {
            Some(child) => visit(tree, child, &mut open),
            None => tree.blocks(blocks_at(dir.as_fd(), name.as_c_str())),
        }
    }
}

fn visit(tree: &mut Tree<'_>, fd: OwnedFd, open: &mut Vec<(OwnedFd, Names)>) {
    let Ok(stat) = fstat(&fd) else {
        return;
    };
    let kind = SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT;
    if kind == SFlag::S_IFREG {
        #[allow(
            clippy::useless_conversion,
            reason = "st_nlink is u64 on x86_64 but u32 on aarch64"
        )]
        let inode = Inode {
            dev: stat.st_dev,
            ino: stat.st_ino,
            links: u64::from(stat.st_nlink),
        };
        tree.file(inode, || match extents(&fd) {
            Some(extents) => Space::Mapped(extents),
            None => Space::Blocks(blocks(&stat)),
        });
        return;
    }
    tree.blocks(blocks(&stat));
    if kind == SFlag::S_IFDIR {
        let names = names(&fd);
        open.push((fd, names));
    }
}

/// Read through a copy of the descriptor, which the listing closes.
fn names(dir: &OwnedFd) -> Names {
    let listing = dir
        .try_clone()
        .ok()
        .and_then(|copy| Dir::from_fd(copy).ok());
    let Some(mut listing) = listing else {
        return Vec::new();
    };
    listing
        .iter()
        .map_while(Result::ok)
        .filter(|entry| !matches!(entry.file_name().to_bytes(), b"." | b".."))
        .map(|entry| (entry.file_name().to_owned(), entry.file_type()))
        .collect()
}

fn blocks(stat: &FileStat) -> u64 {
    u64::try_from(stat.st_blocks)
        .unwrap_or(0)
        .saturating_mul(512)
}

fn blocks_at<P: ?Sized + nix::NixPath>(dir: impl AsFd, name: &P) -> u64 {
    fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_or(0, |stat| blocks(&stat))
}

/// `struct fiemap` from `linux/fiemap.h`, with room for a batch.
#[repr(C)]
struct Request {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    reserved: u32,
    extents: [Mapping; BATCH as usize],
}

/// `struct fiemap_extent`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Mapping {
    logical: u64,
    physical: u64,
    length: u64,
    reserved64: [u64; 2],
    flags: u32,
    reserved: [u32; 3],
}

const BATCH: u32 = 32;
const LAST: u32 = 0x1;
const UNKNOWN: u32 = 0x2;
const SHARED: u32 = 0x2000;
/// `_IOWR('f', 11, struct fiemap)`, the header without the extents.
const FS_IOC_FIEMAP: libc::Ioctl =
    nix::request_code_readwrite!(b'f', 11, std::mem::offset_of!(Request, extents));

/// `None` when the filesystem cannot map the file, as tmpfs cannot.
fn extents(file: &OwnedFd) -> Option<Vec<Extent>> {
    const NONE: Mapping = Mapping {
        logical: 0,
        physical: 0,
        length: 0,
        reserved64: [0; 2],
        flags: 0,
        reserved: [0; 3],
    };
    let mut request = Request {
        start: 0,
        length: u64::MAX,
        flags: 0,
        mapped: 0,
        count: BATCH,
        reserved: 0,
        extents: [NONE; BATCH as usize],
    };
    let mut found = Vec::new();
    loop {
        #[expect(unsafe_code, reason = "nix has no wrapper for FS_IOC_FIEMAP")]
        // SAFETY: `request` is a `struct fiemap` with room for the `count`
        // extents it asks for, and outlives the call.
        let done = unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_FIEMAP, &raw mut request) };
        if done < 0 {
            return None;
        }
        let mapped = usize::try_from(request.mapped).ok()?;
        let batch = request.extents.get(..mapped)?;
        let Some(last) = batch.last() else {
            return Some(found);
        };
        found.extend(batch.iter().map(|mapping| Extent {
            physical: mapping.physical,
            length: mapping.length,
            // Where an unknown extent lies says nothing.
            shared: mapping.flags & (SHARED | UNKNOWN) == SHARED,
        }));
        if last.flags & LAST != 0 {
            return Some(found);
        }
        request.start = last.logical.checked_add(last.length)?;
        request.mapped = 0;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::process::Command;

    use super::*;

    const MIB: u64 = 1024 * 1024;

    /// Bytes nothing compresses or dedupes.
    fn noise(path: &Path, bytes: u64) {
        let mut file = std::fs::File::create(path).expect("file");
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let block: Vec<u8> = (0..bytes)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        file.write_all(&block).expect("written");
        file.sync_all().expect("synced");
    }

    #[test]
    fn a_file_counts_what_it_holds() {
        let tree = tempfile::tempdir().expect("temp dir");
        noise(&tree.path().join("data"), MIB);

        let own = own(&mut Footprint::default(), tree.path());

        assert!((MIB..MIB + 64 * 1024).contains(&own), "{own}");
    }

    #[test]
    fn a_sparse_file_counts_what_it_allocates_not_its_length() {
        let tree = tempfile::tempdir().expect("temp dir");
        let file = std::fs::File::create(tree.path().join("sparse")).expect("file");
        file.set_len(1024 * MIB).expect("a gigabyte of hole");

        let own = own(&mut Footprint::default(), tree.path());

        assert!(own < MIB, "{own}");
    }

    #[test]
    fn a_file_under_two_names_counts_once() {
        let tree = tempfile::tempdir().expect("temp dir");
        noise(&tree.path().join("one"), MIB);
        std::fs::hard_link(tree.path().join("one"), tree.path().join("two")).expect("link");

        let own = own(&mut Footprint::default(), tree.path());

        assert!((MIB..2 * MIB).contains(&own), "{own}");
    }

    /// An agent owns its home and can point a name anywhere.
    #[test]
    fn a_link_out_of_the_tree_is_never_followed() {
        let outside = tempfile::tempdir().expect("temp dir");
        noise(&outside.path().join("big"), MIB);
        let tree = tempfile::tempdir().expect("temp dir");
        std::os::unix::fs::symlink(outside.path(), tree.path().join("out")).expect("link");

        let own = own(&mut Footprint::default(), tree.path());

        assert!(own < MIB, "{own}");
    }

    /// A box's root is a reflinked copy of its image. Needs a filesystem
    /// that clones, as btrfs and XFS do; the test binary's own folder is on
    /// the build's filesystem.
    #[test]
    fn a_reflinked_copy_owns_nothing_it_shares() {
        let here = std::env::current_exe().expect("test binary");
        let near = here.parent().expect("its folder");
        let image = tempfile::tempdir_in(near).expect("temp dir");
        let root = tempfile::tempdir_in(near).expect("temp dir");
        noise(&image.path().join("lib"), MIB);
        let cloned = Command::new("cp")
            .arg("--reflink=always")
            .arg(image.path().join("lib"))
            .arg(root.path().join("lib"))
            .output()
            .expect("cp runs");
        if !cloned.status.success() {
            eprintln!("skipped: {} cannot clone a file", near.display());
            return;
        }
        let mut footprint = Footprint::default();

        let image = own(&mut footprint, image.path());
        let root = own(&mut footprint, root.path());

        assert!(image < 64 * 1024, "{image}");
        assert!(root < 64 * 1024, "{root}");
        assert!(
            (MIB..2 * MIB).contains(&footprint.shared()),
            "{}",
            footprint.shared()
        );
    }
}
