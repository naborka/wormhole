//! What trees on disk hold, every byte counted once. A tree counts the bytes
//! only it holds, which removing it gives back. Bytes several trees hold
//! together, as a reflinked copy and its source do, are counted once, apart.
//! The walk and the reading are the binary's.

use std::collections::{HashMap, HashSet};

/// One run of a file's bytes on disk, as the filesystem maps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    /// Where it lies on the device: files sharing it name the same place.
    pub physical: u64,
    pub length: u64,
    /// Held by another file too: a reflinked copy, a snapshot.
    pub shared: bool,
}

/// What one file takes on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Space {
    Mapped(Vec<Extent>),
    /// Blocks from a filesystem that cannot map a file. Nothing says they
    /// are shared, so they are the file's own.
    Blocks(u64),
}

/// A file by identity, so one with several names is counted once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inode {
    pub dev: u64,
    pub ino: u64,
    pub links: u64,
}

#[derive(Debug, Default)]
pub struct Footprint {
    shared: u64,
    extents: HashSet<(u64, u64)>,
    inodes: HashSet<(u64, u64)>,
}

impl Footprint {
    /// Bytes that more than one file holds, or one file under names in
    /// more than one tree. No tree's own count holds them.
    #[must_use]
    pub fn shared(&self) -> u64 {
        self.shared
    }

    pub fn tree(&mut self) -> Tree<'_> {
        Tree {
            footprint: self,
            own: 0,
            linked: HashMap::new(),
        }
    }

    /// The bytes of `space` only its file holds. The rest is counted here,
    /// once however many files hold it.
    fn count(&mut self, space: Space) -> u64 {
        match space {
            Space::Blocks(bytes) => bytes,
            Space::Mapped(extents) => extents.into_iter().fold(0, |own: u64, extent| {
                if !extent.shared {
                    return own.saturating_add(extent.length);
                }
                if self.extents.insert((extent.physical, extent.length)) {
                    self.shared = self.shared.saturating_add(extent.length);
                }
                own
            }),
        }
    }
}

/// One tree being counted.
#[derive(Debug)]
pub struct Tree<'a> {
    footprint: &'a mut Footprint,
    own: u64,
    /// Files with more than one name, by device and inode.
    linked: HashMap<(u64, u64), Linked>,
}

#[derive(Debug)]
struct Linked {
    met: u64,
    links: u64,
    own: u64,
}

impl Tree<'_> {
    /// A file met under one of its names. `measure` runs at the first only.
    pub fn file(&mut self, inode: Inode, measure: impl FnOnce() -> Space) {
        if inode.links <= 1 {
            let own = self.footprint.count(measure());
            self.own = self.own.saturating_add(own);
            return;
        }
        if let Some(linked) = self.linked.get_mut(&(inode.dev, inode.ino)) {
            linked.met = linked.met.saturating_add(1);
            return;
        }
        let own = self.footprint.count(measure());
        self.linked.insert(
            (inode.dev, inode.ino),
            Linked {
                met: 1,
                links: inode.links,
                own,
            },
        );
    }

    /// Space no other file can hold: a directory's, a link's.
    pub fn blocks(&mut self, bytes: u64) {
        self.own = self.own.saturating_add(bytes);
    }

    /// What removing this tree gives back. A file with a name outside it
    /// stays, so its bytes are shared.
    #[must_use]
    pub fn own(self) -> u64 {
        let Tree {
            footprint,
            mut own,
            linked,
        } = self;
        for (inode, file) in linked {
            if file.met >= file.links {
                own = own.saturating_add(file.own);
            } else if footprint.inodes.insert(inode) {
                footprint.shared = footprint.shared.saturating_add(file.own);
            }
        }
        own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Inode = Inode {
        dev: 1,
        ino: 10,
        links: 1,
    };

    fn mapped(physical: u64, length: u64, shared: bool) -> Space {
        Space::Mapped(vec![Extent {
            physical,
            length,
            shared,
        }])
    }

    fn named(ino: u64, links: u64) -> Inode {
        Inode { dev: 1, ino, links }
    }

    #[test]
    fn bytes_only_one_file_holds_are_its_tree_own() {
        let mut footprint = Footprint::default();
        let mut tree = footprint.tree();

        tree.file(ONE, || mapped(0, 8192, false));
        tree.file(named(11, 1), || Space::Blocks(512));
        tree.blocks(4096);

        assert_eq!(tree.own(), 8192 + 512 + 4096);
        assert_eq!(footprint.shared(), 0);
    }

    /// A box's root is a reflinked copy of its image: removing either alone
    /// gives nothing back, and the disk holds the bytes once.
    #[test]
    fn a_copy_sharing_its_blocks_owns_none_and_they_count_once() {
        let mut footprint = Footprint::default();

        let mut image = footprint.tree();
        image.file(named(20, 1), || mapped(100, 4096, true));
        let image = image.own();
        let mut root = footprint.tree();
        root.file(named(30, 1), || mapped(100, 4096, true));
        let root = root.own();

        assert_eq!((image, root), (0, 0));
        assert_eq!(footprint.shared(), 4096);
    }

    #[test]
    fn a_file_under_two_names_in_one_tree_is_measured_and_counted_once() {
        let mut footprint = Footprint::default();
        let mut tree = footprint.tree();
        let mut measured = 0;

        for _ in 0..2 {
            tree.file(named(40, 2), || {
                measured += 1;
                mapped(0, 4096, false)
            });
        }

        assert_eq!(measured, 1);
        assert_eq!(tree.own(), 4096);
        assert_eq!(footprint.shared(), 0);
    }

    #[test]
    fn a_file_with_a_name_outside_the_tree_is_not_its_own() {
        let mut footprint = Footprint::default();

        for _ in 0..2 {
            let mut tree = footprint.tree();
            tree.file(named(50, 2), || mapped(0, 4096, false));
            assert_eq!(tree.own(), 0);
        }

        assert_eq!(footprint.shared(), 4096);
    }
}
