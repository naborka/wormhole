//! The claim: who holds a box, and who holds a build. An `flock` the
//! kernel ends with the process, so nothing here is ever stale.
//!
//! Whether a box is free is asked by taking its lock, never by reading a
//! list: a list can go stale between the reading and the start. The pid
//! in the lock file is a courtesy for refusals; the lock is the claim.
//!
//! The claim is the lock on the file at the path now. Its holder may
//! unlink the file, so a lock taken on a file opened before that is
//! dropped and taken again.

use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{Flock, FlockArg};
use wormhole_core::manifest::Resume;
use wormhole_core::{home, paths};

use crate::{fail, kept_boxes, report_problems};

pub(crate) struct Claim {
    pub(crate) target: home::Target,
    pub(crate) lock: Flock<std::fs::File>,
}

/// The box `wanted` names by id or alias, from any workspace.
pub(crate) fn claim_named(data_home: &Path, here: &Path, wanted: &str) -> Claim {
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&kept.problems);
    let target = home::target(&kept.records, &kept.keys, here, wanted).unwrap_or_else(|e| fail(&e));
    match claim_key(data_home, &target.key) {
        Some(lock) => Claim { target, lock },
        None => fail(&format!(
            "box {} is already running{}",
            target.id,
            holder(data_home, &target.key)
        )),
    }
}

/// The most recently used free box the role lets this start resume, or
/// another when none is free or `new` is set.
pub(crate) fn claim_free(
    data_home: &Path,
    here: &Path,
    new: bool,
    wanted: home::Wanted<'_>,
    resume: Resume,
) -> Claim {
    // A box whose record cannot be read is not resumed, and a new one
    // would start in its place without a word: report it first.
    let kept = kept_boxes(data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&kept.problems);
    if !new {
        for record in home::resumable(&kept.records, here, wanted, resume) {
            if let Some(lock) = claim_key(data_home, &record.key) {
                if record.serves(here) {
                    println!("box: {} (resumed)", record.id);
                } else {
                    println!(
                        "box: {} (resumed; last used in {})",
                        record.id,
                        record.workspace.display()
                    );
                }
                return Claim {
                    target: home::Target {
                        id: record.id.clone(),
                        key: record.key.clone(),
                        record: Some(record.clone()),
                    },
                    lock,
                };
            }
        }
    }

    // The loser of a race takes the next ordinal, so two `--new` at one
    // instant get two boxes. Ids come from the keys, not the records: a
    // home whose record cannot be read still holds its id.
    let mut taken: Vec<String> = kept
        .keys
        .iter()
        .filter_map(|key| paths::key_id(key))
        .map(str::to_owned)
        .collect();
    loop {
        let id = paths::box_id(here, home::free_ordinal(&taken, here));
        let key = paths::box_key(here, &id);
        if let Some(lock) = claim_key(data_home, &key) {
            println!("box: {id} (new)");
            return Claim {
                target: home::Target {
                    id,
                    key,
                    record: None,
                },
                lock,
            };
        }
        taken.push(id);
    }
}

/// Takes one box's claim, or `None` when another process holds it.
fn claim_key(data_home: &Path, key: &str) -> Option<Flock<std::fs::File>> {
    try_lock(&paths::lock_file(data_home, key)).unwrap_or_else(|e| fail(&e))
}

/// ` (pid N)` for a refusal to append, or empty when the lock file names
/// nobody.
pub(crate) fn holder(data_home: &Path, key: &str) -> String {
    let pid = std::fs::read_to_string(paths::lock_file(data_home, key)).unwrap_or_default();
    match pid.trim() {
        "" => String::new(),
        pid => format!(" (pid {pid})"),
    }
}

/// `Ok(None)` means someone else holds it.
pub(crate) fn try_lock(file: &Path) -> Result<Option<Flock<std::fs::File>>, String> {
    claim(file, None)
}

/// For a report only: the answer can be stale once read, so a decision
/// takes the lock instead. A lock file never made is held by nobody.
pub(crate) fn held(file: &Path) -> bool {
    let Ok(file) = std::fs::File::open(file) else {
        return false;
    };
    matches!(
        Flock::lock(file, FlockArg::LockSharedNonblock),
        Err((_, Errno::EWOULDBLOCK))
    )
}

/// A build's claim. Its file goes when the build ends, while still held,
/// so none is left behind for nobody.
pub(crate) struct BuildClaim {
    file: PathBuf,
    held: Flock<std::fs::File>,
}

impl Drop for BuildClaim {
    fn drop(&mut self) {
        let _ = unlink_held(&self.held, &self.file);
    }
}

/// For a build: one already running makes what this process wants, so
/// its claim is a queue, where a running box's is a refusal.
pub(crate) fn wait_for_build(file: &Path, waiting_for: &str) -> Result<BuildClaim, String> {
    let held = claim(file, Some(waiting_for))?.expect("a claim that waits is always taken");
    Ok(BuildClaim {
        file: file.to_owned(),
        held,
    })
}

/// Ends a claim with no file left. Only by its holder: another process
/// could otherwise claim a new file while this one still works.
pub(crate) fn unlink_held(_held: &Flock<std::fs::File>, file: &Path) -> Result<(), String> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {e}", file.display()))
        }
        _ => Ok(()),
    }
}

/// `waiting_for` names what this waits for; `None` refuses instead.
fn claim(file: &Path, waiting_for: Option<&str>) -> Result<Option<Flock<std::fs::File>>, String> {
    let refused = |e: Errno| format!("cannot claim {}: {e}", file.display());
    let mut said = false;
    loop {
        let lock = match Flock::lock(open_lock(file)?, FlockArg::LockExclusiveNonblock) {
            Ok(lock) => lock,
            Err((open, Errno::EWOULDBLOCK)) => {
                let Some(what) = waiting_for else {
                    return Ok(None);
                };
                if !std::mem::replace(&mut said, true) {
                    println!("{what}; waiting for it to finish");
                }
                Flock::lock(open, FlockArg::LockExclusive).map_err(|(_, e)| refused(e))?
            }
            Err((_, e)) => return Err(refused(e)),
        };
        if still_there(&lock, file)? {
            return Ok(Some(stamp(lock, file)));
        }
    }
}

/// Whether the file locked is the one at `file` now, not one its holder
/// unlinked after this process opened it.
fn still_there(lock: &std::fs::File, file: &Path) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt as _;
    let held = lock
        .metadata()
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    match std::fs::metadata(file) {
        Ok(there) => Ok((there.dev(), there.ino()) == (held.dev(), held.ino())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

/// Never truncated on open: the content belongs to whoever holds the
/// lock, and opening is not holding.
fn open_lock(file: &Path) -> Result<std::fs::File, String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(file)
        .map_err(|e| format!("cannot open {}: {e}", file.display()))
}

/// The pid is a courtesy, so a failed write is reported and the claim
/// stands.
fn stamp(mut lock: Flock<std::fs::File>, file: &Path) -> Flock<std::fs::File> {
    let pid = std::process::id().to_string();
    let wrote = lock
        .set_len(0)
        .and_then(|()| std::io::Write::write_all(&mut *lock, pid.as_bytes()));
    if let Err(e) = wrote {
        eprintln!(
            "wormhole: cannot record the lock holder in {}: {e}",
            file.display()
        );
    }
    lock
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt as _;
    use std::time::{Duration, Instant};

    use super::*;

    /// Whether a process waits for a lock on the file numbered `ino`.
    fn waited_on(ino: u64) -> bool {
        let ino = ino.to_string();
        std::fs::read_to_string("/proc/locks")
            .expect("/proc/locks")
            .lines()
            .filter(|line| line.contains("->"))
            .any(|line| {
                line.split_whitespace()
                    .any(|field| field.rsplit(':').next() == Some(ino.as_str()))
            })
    }

    #[test]
    fn a_builder_whose_file_its_holder_unlinked_claims_the_file_there_now() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("build.lock");
        let first = try_lock(&file).expect("asked").expect("free");
        let old = first.metadata().expect("its inode").ino();
        let waiter = std::thread::spawn({
            let file = file.clone();
            move || wait_for_build(&file, "a build")
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !waited_on(old) {
            assert!(Instant::now() < deadline, "the builder never waited");
            std::thread::sleep(Duration::from_millis(5));
        }

        unlink_held(&first, &file).expect("unlinked");
        drop(first);
        let second = waiter.join().expect("the builder").expect("claimed");

        assert!(
            try_lock(&file).expect("asked").is_none(),
            "two processes hold one claim"
        );
        drop(second);
        assert!(!file.exists(), "a build's claim outlived the build");
    }
}
