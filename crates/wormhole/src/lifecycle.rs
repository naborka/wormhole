//! Ending and changing a kept box: `stop`, `remove`, `reset`, `rename`.
//! Everything that touches a home takes the box's claim first.

use std::path::Path;

use nix::fcntl::Flock;

use crate::attach::{Init, running_box};
use crate::records::{Kept, kept_boxes, report_problems, write_box_record};
use crate::{data_home, fail, here, image, lock, usage};
use wormhole_core::{help, home, paths, run, tui};

/// Asks the box's PID 1 to end, and kills it after `grace`; its own
/// `wormhole box` sees the exit and cleans up. `id` is that process's pid.
pub(crate) fn stop_box(
    data_home: &Path,
    id: u32,
    grace: std::time::Duration,
) -> Result<(), String> {
    use nix::sys::signal::Signal;
    // Gone before the signal was sent is the outcome that was wanted.
    let Some(init) = Init::of(data_home, id)? else {
        return Ok(());
    };
    init.signal(Signal::SIGTERM)?;
    if init.ended_within(grace) {
        Ok(())
    } else {
        init.signal(Signal::SIGKILL)
    }
}

/// How long an agent gets to finish writing its files.
pub(crate) const GRACE: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) fn stop_cmd(args: &[String]) -> ! {
    let [id] = args else {
        usage(&help::usage("stop"));
    };
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    stop_box(&data_home, entry.pid, GRACE).unwrap_or_else(|e| fail(&e));
    println!("stopping box {id}");
    std::process::exit(0);
}

/// The boxes asked for, every record read on the way, and what could not
/// be read.
type Found = (Vec<home::Target>, Vec<home::Record>, Vec<String>);

/// Every name becomes a box before any box is touched: a typo at the end
/// of a list must not leave half of it removed.
fn named(kept: &Kept, workspace: &Path, wanted: &[String]) -> Result<Vec<home::Target>, String> {
    wanted
        .iter()
        .map(|name| home::target(&kept.records, &kept.keys, workspace, name))
        .collect()
}

pub(crate) fn find_targets(
    data_home: &Path,
    workspace: &Path,
    wanted: &[String],
) -> Result<Found, String> {
    let kept = kept_boxes(data_home)?;
    let found = named(&kept, workspace, wanted)?;
    Ok((found, kept.records, kept.problems))
}

/// [`find_targets`] for a command: a name nothing answers to ends the
/// process. The records come back so a rename can ask whether an alias is
/// free without reading every home twice.
fn targets(data_home: &Path, wanted: &[String]) -> (Vec<home::Target>, Vec<home::Record>) {
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    // Said before the refusal: an unreadable home may be the box asked for.
    report_problems(&kept.problems);
    let found = named(&kept, &here(), wanted).unwrap_or_else(|e| fail(&e));
    (found, kept.records)
}

fn one_target(data_home: &Path, wanted: &str) -> (home::Target, Vec<home::Record>) {
    let (mut found, kept) = targets(data_home, &[wanted.to_owned()]);
    (found.remove(0), kept)
}

/// A box whose claim this process holds. The lifecycle verbs exist only
/// on it, so none can touch a home an agent is writing to.
pub(crate) struct Claimed<'a> {
    target: &'a home::Target,
    _claim: Flock<std::fs::File>,
}

impl<'a> Claimed<'a> {
    pub(crate) fn take(data_home: &Path, target: &'a home::Target) -> Result<Self, String> {
        let claim =
            lock::try_lock(&paths::lock_file(data_home, &target.key))?.ok_or_else(|| {
                format!(
                    "box {id} is running{held}; `wormhole stop {id}` first",
                    id = target.id,
                    held = lock::holder(data_home, &target.key)
                )
            })?;
        Ok(Claimed {
            target,
            _claim: claim,
        })
    }

    /// The lock file stays: it is the claim held right now, and unlinking
    /// it would let another start claim the same box on a new file while
    /// this one is still deleting. `gc` reclaims it.
    pub(crate) fn remove(&self, data_home: &Path) -> Result<(), String> {
        image::remove(&paths::home_dir(data_home, &self.target.key))?;
        image::remove(&paths::record_file(data_home, &self.target.key))
    }

    pub(crate) fn reset(&self, data_home: &Path) -> Result<(), String> {
        let home = paths::home_dir(data_home, &self.target.key);
        image::remove(&home)?;
        std::fs::create_dir_all(&home)
            .map_err(|e| format!("cannot create box home {}: {e}", home.display()))?;
        // Written again: an older wormhole's record was in the home just
        // emptied.
        self.target
            .record
            .as_ref()
            .map_or(Ok(()), |record| write_box_record(data_home, record))
    }

    /// Only for a stopped box, which the claim proves: a running box's
    /// registry entry carries the alias it started under, nothing rewrites
    /// it, and `attach` finds a box by that entry.
    pub(crate) fn rename(
        &self,
        data_home: &Path,
        kept: &[home::Record],
        alias: &str,
    ) -> Result<(), String> {
        let record = self.target.record.as_ref().ok_or_else(|| {
            format!(
                "box {id} has no readable record, so it has nothing to name; \
                 start it once, or `wormhole remove {id}`",
                id = self.target.id
            )
        })?;
        if let Some(taken) = home::alias_conflict(kept, alias, &record.id) {
            return Err(home::alias_taken(alias, &taken.id));
        }
        let renamed = home::Record {
            alias: Some(alias.to_owned()),
            ..record.clone()
        };
        write_box_record(data_home, &renamed)
    }
}

pub(crate) fn remove_cmd(args: &[String]) -> ! {
    let parsed = run::parse_remove_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (found, _) = targets(&data_home, &parsed.ids);
    for target in &found {
        let claimed = Claimed::take(&data_home, target).unwrap_or_else(|e| fail(&e));
        claimed.remove(&data_home).unwrap_or_else(|e| fail(&e));
        println!("{}", tui::Act::Remove(target.id.clone()).done());
    }
    std::process::exit(0);
}

pub(crate) fn reset_cmd(args: &[String]) -> ! {
    let parsed = run::parse_reset_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (target, _) = one_target(&data_home, &parsed.id);
    let claimed = Claimed::take(&data_home, &target).unwrap_or_else(|e| fail(&e));
    claimed.reset(&data_home).unwrap_or_else(|e| fail(&e));
    println!("{}", tui::Act::Reset(target.id).done());
    std::process::exit(0);
}

pub(crate) fn rename_cmd(args: &[String]) -> ! {
    let parsed = run::parse_rename_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (target, kept) = one_target(&data_home, &parsed.id);
    let claimed = Claimed::take(&data_home, &target).unwrap_or_else(|e| fail(&e));
    claimed
        .rename(&data_home, &kept, &parsed.alias)
        .unwrap_or_else(|e| fail(&e));
    println!("box {} is now {}", target.id, parsed.alias);
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use nix::sys::signal::{SigSet, SigmaskHow, Signal, sigprocmask};
    use wormhole_core::registry;

    use super::*;

    #[test]
    fn a_box_that_does_not_end_when_asked_is_killed_once_the_grace_is_over() {
        let data = tempfile::tempdir().expect("temp dir");
        let mut command = Command::new("sleep");
        command.arg("300");
        #[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
        // SAFETY: sigprocmask is async-signal-safe and touches only the child.
        unsafe {
            command.pre_exec(|| {
                let term = SigSet::from(Signal::SIGTERM);
                sigprocmask(SigmaskHow::SIG_BLOCK, Some(&term), None)?;
                Ok(())
            });
        }
        let mut init = command.spawn().expect("a process to stand in for the init");
        let pid = init.id();
        let box_dir = paths::box_dir(data.path(), pid);
        std::fs::create_dir_all(&box_dir).expect("box dir");
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("its stat");
        let started = registry::start_time(&stat).expect("a start time");
        std::fs::write(box_dir.join("init.pid"), registry::init_line(pid, started))
            .expect("init.pid");

        let stopped = stop_box(data.path(), pid, Duration::from_millis(50));

        // A kill is delivered when the kernel gets to it, so this waits a
        // little; a regression must fail here, not wait out the `sleep`.
        let deadline = Instant::now() + Duration::from_secs(5);
        let ended = loop {
            match init.try_wait().expect("the init can be waited for") {
                Some(ended) => break ended,
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                None => {
                    let _ = init.kill();
                    panic!("the init outlived the stop: {stopped:?}");
                }
            }
        };
        assert_eq!(stopped, Ok(()));
        assert_eq!(ended.signal(), Some(Signal::SIGKILL as i32), "{ended}");
    }
}
