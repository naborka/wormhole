//! Ending and changing a kept box: `stop`, `remove`, `reset`, `rename`.
//! Everything that touches a home takes the box's claim first.

use std::path::Path;

use nix::fcntl::Flock;

use crate::attach::{init_pid, running_box};
use crate::records::{kept_boxes, report_problems, write_box_record};
use crate::{data_home, fail, here, image, lock, usage};
use wormhole_core::{help, home, paths, run, tui};

/// Kills a box's PID 1. Its own `wormhole box` sees the exit and cleans
/// up; a box already going away is not an error.
///
/// Reports rather than swallows. Both callers have somewhere to put a
/// failure — the command on stderr, the panel on its own screen — and a
/// stop that could not happen must never look like one that did.
pub(crate) fn stop_box(data_home: &Path, id: u32) -> Result<(), String> {
    let init = init_pid(data_home, id)?;
    match nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(init as i32),
        nix::sys::signal::Signal::SIGKILL,
    ) {
        // Gone before the signal landed is the outcome that was wanted.
        Ok(()) | Err(nix::errno::Errno::ESRCH) => Ok(()),
        Err(e) => Err(format!("cannot stop the box's init {init}: {e}")),
    }
}

/// `wormhole stop <id>`: end a running box from anywhere.
///
/// A box outlives the terminal that started it, so ending one cannot
/// require sitting in the panel — which is what `d` alone meant. Takes
/// the same id `ps` prints and `attach` accepts.
pub(crate) fn stop_cmd(args: &[String]) -> ! {
    let [id] = args else {
        usage(&help::usage("stop"));
    };
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    stop_box(&data_home, entry.pid).unwrap_or_else(|e| fail(&e));
    println!("stopping box {id}");
    std::process::exit(0);
}

/// The boxes named on a command line, and what the scan could not read.
///
/// Every name becomes a box before any of them is touched: half a list
/// removed and the rest refused over a typo at the end is the worst
/// outcome a removal can have, and this is what makes it impossible.
///
/// Fallible, because the panel owns its terminal and has a line of its own
/// to say this on. `targets` is the same answer for a command, which has
/// nothing else to do with a refusal.
/// What one lookup found: the boxes asked for, every record it read on the
/// way — the commands that follow need them — and what it could not read.
type Found = (Vec<home::Target>, Vec<home::Record>, Vec<String>);

pub(crate) fn find_targets(
    data_home: &Path,
    workspace: &Path,
    wanted: &[String],
) -> Result<Found, String> {
    let kept = kept_boxes(data_home)?;
    let found = wanted
        .iter()
        .map(|name| home::target(&kept.records, &kept.keys, workspace, name))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((found, kept.records, kept.problems))
}

/// The same, for a command: what the scan could not read is said on
/// stderr, and a name nothing answers to ends the process.
///
/// The kept records come back with the targets because the commands that
/// follow need them — renaming asks whether a name is free — and reading
/// every home twice for one command is reading it once too often.
fn targets(data_home: &Path, wanted: &[String]) -> (Vec<home::Target>, Vec<home::Record>) {
    let (found, kept, problems) =
        find_targets(data_home, &here(), wanted).unwrap_or_else(|e| fail(&e));
    // A home we could not read may be the very box being asked for, so
    // the reason is said before the refusal rather than swallowed by it.
    report_problems(&problems);
    (found, kept)
}

/// The one box a command names. [`targets`] for the commands that take
/// several, this for the ones that take exactly one.
fn one_target(data_home: &Path, wanted: &str) -> (home::Target, Vec<home::Record>) {
    let (mut found, kept) = targets(data_home, &[wanted.to_owned()]);
    (found.remove(0), kept)
}

/// A box whose claim this process holds, and the only thing the lifecycle
/// verbs will act on.
///
/// The claim is the only honest answer to "is this box running": reading a
/// list can go stale between the reading and the removal, and taking the
/// lock cannot. Making it the *type* rather than a line at the top of
/// three functions is what stops the fourth verb from forgetting it — a
/// verb that never sees a `Claimed` cannot touch a home an agent is
/// writing to.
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

    /// Takes the box away: the home it kept.
    ///
    /// The lock file stays. It is the claim being held right now, and
    /// unlinking it would let another start take a second, different lock
    /// on the same box while this one is still deleting. It costs nothing,
    /// it is reused when the ordinal is, and `gc` reclaims the rest.
    pub(crate) fn remove(&self, data_home: &Path) -> Result<(), String> {
        image::remove(&paths::home_dir(data_home, &self.target.key))?;
        image::remove(&paths::record_file(data_home, &self.target.key))
    }

    /// Empties the home and keeps the box's record.
    ///
    /// The box survives: same id, same name, same workspace, same role.
    /// Only what the agent put there is gone — which is the difference
    /// between starting over and starting somewhere else, and the reason
    /// this is not `remove` followed by `box --new`.
    pub(crate) fn reset(&self, data_home: &Path) -> Result<(), String> {
        let home = paths::home_dir(data_home, &self.target.key);
        image::remove(&home)?;
        std::fs::create_dir_all(&home)
            .map_err(|e| format!("cannot create box home {}: {e}", home.display()))?;
        // Written again because an older wormhole's record was in the
        // home just emptied. A box with none is left empty, which is what
        // it already was: the next start writes one.
        self.target
            .record
            .as_ref()
            .map_or(Ok(()), |record| write_box_record(data_home, record))
    }

    /// Sets what the box answers to besides its id.
    ///
    /// Refused while it runs, which the claim has already proved: a
    /// running box's registry entry carries the name it started under,
    /// nothing rewrites that entry in flight, and a rename `attach` could
    /// not follow would be a rename in name only.
    pub(crate) fn rename(
        &self,
        data_home: &Path,
        kept: &[home::Record],
        alias: &str,
    ) -> Result<(), String> {
        // A name lives in the record, so a box with none has nothing to
        // rename — and nothing that says which workspace the name would
        // belong to. Starting it once writes the record this needs.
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

/// `wormhole remove <id|name>...`: take boxes away.
///
/// `gc` reclaims what it can *prove* is dead. This removes a box that is
/// merely finished with, which nothing else could ever prove.
pub(crate) fn remove_cmd(args: &[String]) -> ! {
    let parsed = run::parse_remove_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (found, _) = targets(&data_home, &parsed.ids);
    for target in &found {
        let claimed = Claimed::take(&data_home, target).unwrap_or_else(|e| fail(&e));
        claimed.remove(&data_home).unwrap_or_else(|e| fail(&e));
        // The panel's sentence, said here too: one act, one thing it is
        // reported as, whichever surface asked for it.
        println!("{}", tui::Act::Remove(target.id.clone()).done());
    }
    std::process::exit(0);
}

/// `wormhole reset <id|name>`: keep the box, throw away what is in it.
pub(crate) fn reset_cmd(args: &[String]) -> ! {
    let parsed = run::parse_reset_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let (target, _) = one_target(&data_home, &parsed.id);
    let claimed = Claimed::take(&data_home, &target).unwrap_or_else(|e| fail(&e));
    claimed.reset(&data_home).unwrap_or_else(|e| fail(&e));
    println!("{}", tui::Act::Reset(target.id).done());
    std::process::exit(0);
}

/// `wormhole rename <id|name> <new name>`: the name you type instead of
/// twelve hex characters, settable without starting the box.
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
