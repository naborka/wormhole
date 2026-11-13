//! `wormhole attach`: a second terminal into a running box.

use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::Path;

use nix::errno::Errno;
use nix::sys::signal::Signal;

use crate::confined::Confined;
use crate::records::{live_boxes, read_baked_env, report_problems, write_baked_env};
use crate::start::refuse_unfilled;
use crate::{boundary, data_home, fail, host_env, terminfo, usage};
use wormhole_core::{boxenv, home, paths, registry, run};

/// The running box `wanted` names by id or alias. Exits with a refusal
/// when none does.
pub(crate) fn running_box(data_home: &Path, wanted: &str) -> registry::Entry {
    let (live, problems) = live_boxes(data_home).unwrap_or_else(|e| fail(&e));
    // Said before the refusal: an unreadable entry may be the box asked for.
    report_problems(&problems);
    // The rule a kept box is found by, so `stop api` and `box --id api`
    // never mean two boxes.
    live.into_iter()
        .find(|entry| home::answers_to(&entry.box_id, entry.alias.as_deref(), wanted))
        .unwrap_or_else(|| {
            fail(&format!(
                "no box {wanted} is running; `wormhole ps` lists the running ones \
                 and `--all` every kept one"
            ))
        })
}

/// The box's PID 1, held by a pidfd: a signal or a join reaches that
/// process or nothing, never one that took its pid after it ended.
pub(crate) struct Init {
    fd: OwnedFd,
    pid: u32,
}

impl Init {
    /// `None` when it has ended. `id` is the pid of the `wormhole box`
    /// that owns the box.
    pub(crate) fn of(data_home: &Path, id: u32) -> Result<Option<Init>, String> {
        let file = paths::box_dir(data_home, id).join("init.pid");
        let text = std::fs::read_to_string(&file)
            .map_err(|e| format!("cannot read the box's init pid: {e}"))?;
        let (pid, started) =
            registry::parse_init(&text).ok_or_else(|| format!("corrupt init.pid: {text:?}"))?;
        // SAFETY: integers in, a new descriptor or -1 out.
        #[expect(unsafe_code, reason = "pidfd_open has no wrapper in nix")]
        let fd = unsafe { nix::libc::syscall(nix::libc::SYS_pidfd_open, pid, 0) };
        let fd = match i32::try_from(fd) {
            Ok(fd) if fd >= 0 => fd,
            _ if Errno::last() == Errno::ESRCH => return Ok(None),
            _ => return Err(format!("cannot hold the box's init: {}", Errno::last())),
        };
        // SAFETY: the kernel just returned it, and nothing else owns it.
        #[expect(unsafe_code, reason = "a raw descriptor becomes owned once")]
        let init = Init {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            pid,
        };
        // Held first, compared second: a pid reused before the hold has
        // another start time.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        Ok((registry::start_time(&stat) == Some(started)).then_some(init))
    }

    pub(crate) fn signal(&self, signal: Signal) -> Result<(), String> {
        // SAFETY: a descriptor this value owns, a signal number, no siginfo.
        #[expect(unsafe_code, reason = "pidfd_send_signal has no wrapper in nix")]
        let sent = unsafe {
            nix::libc::syscall(
                nix::libc::SYS_pidfd_send_signal,
                self.fd.as_raw_fd(),
                signal as nix::libc::c_int,
                std::ptr::null::<nix::libc::siginfo_t>(),
                0,
            )
        };
        match sent {
            0 => Ok(()),
            _ if Errno::last() == Errno::ESRCH => Ok(()),
            _ => Err(format!("cannot signal the box's init: {}", Errno::last())),
        }
    }
}

impl Init {
    /// A pidfd reads as ready once its process has ended.
    pub(crate) fn ended_within(&self, timeout: std::time::Duration) -> bool {
        use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
        let mut held = [PollFd::new(self.fd.as_fd(), PollFlags::POLLIN)];
        let timeout = PollTimeout::try_from(timeout).unwrap_or(PollTimeout::MAX);
        matches!(poll(&mut held, timeout), Ok(ready) if ready > 0)
    }

    /// Whether the box has a network of its own: this machine's is not a
    /// session's to join, and needs no joining.
    pub(crate) fn own_network(&self) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let net = |of: &str| std::fs::metadata(format!("/proc/{of}/ns/net")).map(|n| n.ino());
        net(&self.pid.to_string()).ok() != net("self").ok()
    }
}

impl AsFd for Init {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

pub(crate) fn attach(args: &[String]) -> ! {
    let parsed = run::parse_attach_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    attach_box(&parsed.id, parsed.command, &parsed.env)
}

fn attach_box(id: &str, command: Vec<String>, env_args: &[run::EnvArg]) -> ! {
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    let host = host_env();
    let box_dir = paths::box_dir(&data_home, entry.pid);
    let baked = read_baked_env(&box_dir).unwrap_or_else(|e| fail(&e));
    let (refreshed, changes) = boxenv::refresh(&baked, env_args, &host);
    refuse_unfilled(env_args, &refreshed);
    if let Some(line) = boxenv::diff_line(&changes) {
        println!("{line}");
    }
    if !changes.is_empty() {
        write_baked_env(&box_dir, &refreshed);
    }
    let env = boxenv::to_env(&refreshed);
    // This terminal is rarely the one the box started in. Its description
    // is carried in before the join, or the box could not look it up. Best
    // effort: a terminal the host cannot describe stays as it is.
    if let Ok(kept) = Confined::beneath(&paths::home_dir(&data_home, &entry.key())) {
        terminfo::carry(&host, &kept);
    }
    let init = Init::of(&data_home, entry.pid)
        .unwrap_or_else(|e| fail(&e))
        .unwrap_or_else(|| fail(&format!("box {id} is ending")));
    boundary::attach(&init, &entry.workspace, &command, env)
}
