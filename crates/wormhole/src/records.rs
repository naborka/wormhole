//! What the host keeps about each box, never in its home: its record, and
//! while it runs its registry entry and its baked env.

use std::path::{Path, PathBuf};

use crate::confined::Confined;
use crate::{DEAD, fail, image, lock, replace_file};
use wormhole_core::{boxenv, home, paths, registry};

/// One unreadable home goes to `problems` and never hides the rest. An
/// unreadable homes directory is an error: "no boxes" would be a lie.
pub(crate) fn kept_boxes(data_home: &Path) -> Result<Kept, String> {
    let homes = paths::homes_dir(data_home);
    let mut kept = Kept::default();
    let dir = match std::fs::read_dir(&homes) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(kept),
        Err(e) => return Err(format!("cannot read {}: {e}", homes.display())),
    };
    for entry in dir.flatten() {
        let Ok(key) = entry.file_name().into_string() else {
            continue;
        };
        match read_record(data_home, &key) {
            Ok(record) => kept.records.push(record),
            Err(problem) => kept.problems.push(problem),
        }
        kept.keys.push(key);
    }
    Ok(kept)
}

/// `keys` holds every home, readable record or not: `home::target` names
/// a box whose record cannot be read by its key.
#[derive(Default)]
pub(crate) struct Kept {
    pub(crate) records: Vec<home::Record>,
    pub(crate) keys: Vec<String>,
    pub(crate) problems: Vec<String>,
}

/// The host's copy when there is one; only without it, what an older
/// wormhole left in the home. The reason is returned, never printed: the
/// panel calls this every second while it owns the terminal.
pub(crate) fn read_record(data_home: &Path, key: &str) -> Result<home::Record, String> {
    let file = paths::record_file(data_home, key);
    match std::fs::read_to_string(&file) {
        Ok(text) => return home::parse(&text, key).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    }
    let home = paths::home_dir(data_home, key);
    let legacy = |file| {
        Confined::beneath(&home)
            .and_then(|kept| kept.read_text(file))
            .ok()
            .flatten()
    };
    if let Some(text) = legacy(home::LEGACY_RECORD) {
        return home::parse(&text, key).map_err(|e| format!("{}: {e}", home.display()));
    }
    legacy(home::LEGACY_STAMP)
        .and_then(|stamped| home::from_legacy(&home, &stamped))
        .ok_or_else(|| format!("{} holds no box record", home.display()))
}

/// Never for the panel: it owns the terminal and draws problems itself.
pub(crate) fn report_problems(problems: &[String]) {
    for problem in problems {
        eprintln!("wormhole: {problem}");
    }
}

/// Written on every start. Keeps the first start's time and every
/// workspace the box ran in before.
pub(crate) fn write_record(data_home: &Path, record: home::Record) {
    let record = match read_record(data_home, &record.key) {
        Ok(mut kept) => {
            let kept_ssh = kept.ssh_hosts.take();
            home::Record {
                created_unix: Some(kept.created_unix)
                    .filter(|created| *created != 0)
                    .unwrap_or(record.created_unix),
                earlier: kept.ran_in(&record.workspace).earlier,
                ssh_hosts: record.ssh_hosts.or(kept_ssh),
                ..record
            }
        }
        Err(_) => record,
    };
    write_box_record(data_home, &record).unwrap_or_else(|e| fail(&e));
}

/// Written in one step: every other wormhole on the host scans this file
/// and must never read half of one.
pub(crate) fn register_box(box_dir: &Path, entry: registry::Entry) {
    let text = registry::to_toml(&entry).unwrap_or_else(|e| fail(&e));
    replace_file(&box_dir.join("box.toml"), &text)
        .unwrap_or_else(|e| fail(&format!("cannot write the box registry entry: {e}")));
}

/// `None` when it cannot be read: a box mid-start has not written one yet.
pub(crate) fn running_entry(box_dir: &Path) -> Option<registry::Entry> {
    let text = std::fs::read_to_string(box_dir.join("box.toml")).ok()?;
    registry::parse(&text).ok()
}

/// Every box whose process still runs, oldest first. Reaps the directories
/// of those that died.
///
/// Liveness is decided before the entry is read: a dead box is reaped
/// whatever its entry says, even unreadable.
///
/// One unreadable entry is returned beside the others. An unreadable
/// registry is an error: "no boxes running" would be a lie.
pub(crate) fn live_boxes(data_home: &Path) -> Result<(Vec<registry::Entry>, Vec<String>), String> {
    let boxes = paths::boxes_dir(data_home);
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    let dir = match std::fs::read_dir(&boxes) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((entries, problems)),
        Err(e) => return Err(format!("cannot read {}: {e}", boxes.display())),
    };
    for found in dir.flatten() {
        let path = found.path();
        // `reap` renames a dead box's directory to `<pid>.dead`: not a pid,
        // so no scan reaps it twice.
        let Some(pid) = box_dir_pid(&path) else {
            // The process deleting it may have exited first. Every scan
            // starts the deletion again, so no root copy is orphaned.
            if path.extension().is_some_and(|ext| ext == DEAD) {
                image::discard_detached(&path);
            }
            continue;
        };
        if !running(&path, pid) {
            reap(&path);
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path.join("box.toml")) else {
            continue; // a box that has not written its entry yet
        };
        match registry::parse(&text) {
            Ok(entry) => entries.push(entry),
            Err(e) => problems.push(format!("box {pid} has an unreadable entry: {e}")),
        }
    }
    entries.sort_by_key(|entry| entry.started_unix);
    Ok((entries, problems))
}

/// `None` for a name that is not a pid, like `<pid>.dead`.
pub(crate) fn box_dir_pid(box_dir: &Path) -> Option<u32> {
    box_dir.file_name()?.to_str()?.parse().ok()
}

/// Its `wormhole box` holds the lock, or has not registered yet and is
/// still there. A pid alone would be reused: a dead box would look alive.
pub(crate) fn running(box_dir: &Path, pid: u32) -> bool {
    lock::held(&paths::box_lock(box_dir))
        || !box_dir.join("box.toml").exists() && PathBuf::from(format!("/proc/{pid}")).is_dir()
}

/// The O(1) rename makes the directory invisible to `live_boxes` at once.
/// The deletion of its root copy runs detached, so no scan waits for it.
pub(crate) fn reap(box_dir: &Path) {
    let trash = box_dir.with_extension(DEAD);
    if std::fs::rename(box_dir, &trash).is_err() {
        // Another scan got there first, or it is already gone.
        return;
    }
    image::discard_detached(&trash);
}

/// The one writer of a record. In one step: the panel reads this file
/// once a second. Then what an older wormhole left in the home is removed,
/// so no copy the agent can edit stays to be read.
pub(crate) fn write_box_record(data_home: &Path, record: &home::Record) -> Result<(), String> {
    replace_file(
        &paths::record_file(data_home, &record.key),
        home::to_toml(record)?,
    )?;
    let home = paths::home_dir(data_home, &record.key);
    if !home.is_dir() {
        return Ok(());
    }
    let kept = Confined::beneath(&home)?;
    [home::LEGACY_RECORD, home::LEGACY_STAMP]
        .iter()
        .try_for_each(|legacy| kept.remove(legacy))
}

/// Secrets live in this file, so it is born owner-only.
pub(crate) fn write_baked_env(box_dir: &Path, baked: &boxenv::BakedEnv) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let text = boxenv::to_toml(baked).unwrap_or_else(|e| fail(&e));
    let file = paths::baked_env(box_dir);
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", file.display())));
}

/// A box whose environment cannot be read gets no session: the
/// attacher's own would carry the whole host environment in.
pub(crate) fn read_baked_env(box_dir: &Path) -> Result<boxenv::BakedEnv, String> {
    let file = paths::baked_env(box_dir);
    let text = std::fs::read_to_string(&file).map_err(|e| {
        format!(
            "cannot read the box's environment {}: {e}; stop the box and start it again",
            file.display()
        )
    })?;
    boxenv::parse(&text)
}
