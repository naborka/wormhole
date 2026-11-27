//! Bind mounts made through descriptors, with the kernel's newer mount
//! calls: once a source is opened, no name is resolved again.

use std::ffi::{CStr, c_uint};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

use nix::fcntl::{AT_FDCWD, OFlag, OpenHow, ResolveFlag, openat2};
use nix::libc;

const HERE: &CStr = c"";

/// A plan names sources with no link in their path, so a link found now
/// was put there after the plan: refused, never followed.
pub(crate) fn open_source(source: &Path) -> Result<OwnedFd, String> {
    let how = OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS);
    openat2(AT_FDCWD, source, how).map_err(|e| {
        format!(
            "cannot open {}: {e}; a link in its path is refused",
            source.display()
        )
    })
}

/// A detached copy of the tree at `source`, submounts included, as
/// `mount --rbind` makes.
pub(crate) fn clone(source: &OwnedFd) -> io::Result<OwnedFd> {
    let flags = libc::OPEN_TREE_CLONE
        | libc::OPEN_TREE_CLOEXEC
        | libc::AT_EMPTY_PATH as c_uint
        | libc::AT_RECURSIVE as c_uint;
    #[expect(unsafe_code, reason = "libc has no wrapper for open_tree")]
    // SAFETY: `source` is open and `HERE` is NUL-terminated; both outlive the call.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_open_tree,
            source.as_raw_fd(),
            HERE.as_ptr(),
            flags,
        )
    };
    let fd = i32::try_from(fd).map_err(|_| io::Error::from_raw_os_error(libc::EBADF))?;
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    #[expect(
        unsafe_code,
        reason = "taking ownership of a descriptor the kernel returned"
    )]
    // SAFETY: `fd` was just returned by open_tree, and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Every mount in the detached `tree`, not only its top: a writable mount
/// under a read-only grant would be a way to write it.
pub(crate) fn make_read_only(tree: &OwnedFd) -> io::Result<()> {
    let attr = libc::mount_attr {
        attr_set: libc::MOUNT_ATTR_RDONLY,
        attr_clr: 0,
        propagation: 0,
        userns_fd: 0,
    };
    let flags = (libc::AT_EMPTY_PATH | libc::AT_RECURSIVE) as c_uint;
    #[expect(unsafe_code, reason = "libc has no wrapper for mount_setattr")]
    // SAFETY: `tree` is open, `HERE` NUL-terminated, and `attr` is read for
    // exactly its own size; all outlive the call.
    let done = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            tree.as_raw_fd(),
            HERE.as_ptr(),
            flags,
            &raw const attr,
            size_of::<libc::mount_attr>(),
        )
    };
    checked(done)
}

/// Mounts the detached `tree` on what `point` holds.
pub(crate) fn attach(tree: &OwnedFd, point: &OwnedFd) -> io::Result<()> {
    let flags = libc::MOVE_MOUNT_F_EMPTY_PATH | libc::MOVE_MOUNT_T_EMPTY_PATH;
    #[expect(unsafe_code, reason = "libc has no wrapper for move_mount")]
    // SAFETY: both descriptors are open and `HERE` is NUL-terminated; all
    // outlive the call.
    let done = unsafe {
        libc::syscall(
            libc::SYS_move_mount,
            tree.as_raw_fd(),
            HERE.as_ptr(),
            point.as_raw_fd(),
            HERE.as_ptr(),
            flags,
        )
    };
    checked(done)
}

fn checked(returned: libc::c_long) -> io::Result<()> {
    if returned == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_reached_through_a_link_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let base = dir.path().canonicalize().expect("resolved");
        let real = base.join("real");
        std::fs::create_dir(&real).expect("dir");
        std::fs::write(real.join("file"), "x").expect("file");
        std::os::unix::fs::symlink(&real, base.join("link")).expect("link");

        assert!(open_source(&real).is_ok());
        assert!(open_source(&real.join("file")).is_ok());
        for linked in [base.join("link"), base.join("link/file")] {
            let refused = open_source(&linked).expect_err("followed a link");
            assert!(refused.contains("link in its path"), "{refused}");
        }
    }
}
