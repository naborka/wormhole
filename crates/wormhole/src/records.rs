//! What the host keeps about each box, beside its claim and never in its
//! home: its record, its registry entry while it runs, its baked env.

use std::path::{Path, PathBuf};

use crate::confined::Confined;
use crate::{DEAD, fail, image, replace_file};
use wormhole_core::{boxenv, home, paths, registry};

/// Every box this host keeps, read from the homes that hold them, and
/// what could not be read. A home that cannot be read is set aside rather
/// than taking the whole listing down: one bad directory must not hide the
/// rest. The homes directory itself is the exception, for the same reason
/// the registry is: nothing kept there could be listed, and "no boxes"
/// would be a lie.
pub(crate) fn kept_boxes(data_home: &Path) -> Result<Kept, String> {
    let homes = paths::homes_dir(data_home);
    let mut kept = Kept::default();
    let dir = match std::fs::read_dir(&homes) {
        Ok(dir) => dir,
        // Nothing has been kept yet, which is not a problem with anything.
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

/// One walk of the homes: the records that could be read, the key of
/// every home — `home::target` names a box whose record cannot be read by
/// it — and what could not be read.
#[derive(Default)]
pub(crate) struct Kept {
    pub(crate) records: Vec<home::Record>,
    pub(crate) keys: Vec<String>,
    pub(crate) problems: Vec<String>,
}

/// One box's record, or why it could not be read.
///
/// The host's copy when there is one, and only then what an older
/// wormhole left in the home: its record, or before boxes had ids, the
/// bare workspace stamp, read as that workspace's first box. Both are
/// moved out at the box's next start.
///
/// The reason is returned, never printed: the panel calls this every
/// second while it owns the terminal, and a reader that writes there
/// draws over the screen.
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

/// Says once, on stderr, what a scan could not read. Every surface but
/// the panel reports this way; the panel draws them on its own screen.
pub(crate) fn report_problems(problems: &[String]) {
    for problem in problems {
        eprintln!("wormhole: {problem}");
    }
}

/// Writes the box's own record, fresh on every start: what it is, where it
/// works and when it last ran, so `ps --all` can list it and `--id` can
/// bring it back. The first start's time and every workspace it ran in
/// before are kept.
///
/// Takes the record whole: three `Option<&str>` in a row once let a start
/// file its name as its role's identity, and named fields cannot be passed
/// in the wrong order.
pub(crate) fn write_record(data_home: &Path, record: home::Record) {
    let record = match read_record(data_home, &record.key) {
        Ok(kept) => home::Record {
            created_unix: Some(kept.created_unix)
                .filter(|created| *created != 0)
                .unwrap_or(record.created_unix),
            earlier: kept.ran_in(&record.workspace).earlier,
            ..record
        },
        Err(_) => record,
    };
    write_box_record(data_home, &record).unwrap_or_else(|e| fail(&e));
}

/// Writes this box's registry entry beside its root copy. A failure here
/// is loud: a box that cannot be listed would undermine everything N7+
/// builds on it.
///
/// In one step, because every other wormhole on the host scans this file
/// while we write it: a reader that caught a half-written entry used to
/// take `ps`, the panel and every starting box down with it.
pub(crate) fn register_box(box_dir: &Path, entry: registry::Entry) {
    let text = registry::to_toml(&entry).unwrap_or_else(|e| fail(&e));
    replace_file(&box_dir.join("box.toml"), &text)
        .unwrap_or_else(|e| fail(&format!("cannot write the box registry entry: {e}")));
}

/// A running box's entry, as it wrote it at start. `None` when it cannot
/// be read: a box mid-start has not written one yet.
pub(crate) fn running_entry(box_dir: &Path) -> Option<registry::Entry> {
    let text = std::fs::read_to_string(box_dir.join("box.toml")).ok()?;
    registry::parse(&text).ok()
}

/// Every box whose process still runs, oldest first, reaping the entries
/// of those that died without cleanup along the way.
///
/// A box directory is named by its owning pid, so liveness is decided from
/// the name and the entry is read only for a box that is still there. That
/// order is what lets a dead box be reaped whatever its entry says — even
/// unreadable, even absent because it died mid-start.
///
/// One entry it cannot read is that box's problem and is returned beside
/// the others; a registry it cannot read at all is nobody's box and is an
/// error, because "no boxes running" would then be a lie.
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
        // Only a directory named by a pid is an entry. `reap` renames a
        // dead box's to `<pid>.dead`, which this skips while it is being
        // deleted — otherwise every scan would reap it again.
        let Some(pid) = box_dir_pid(&path) else {
            // Unless the deletion never finished: the process that started
            // it may have exited first. Any later scan picks it back up,
            // so a whole root copy cannot be orphaned on the disk.
            if path.extension().is_some_and(|ext| ext == DEAD) {
                image::discard_detached(&path);
            }
            continue;
        };
        if !alive(pid) {
            reap(&path);
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path.join("box.toml")) else {
            continue; // a box that has not written its entry yet
        };
        // The entry belongs to another process: one file we cannot read
        // must not take down a listing, a panel tick or a starting box.
        match registry::parse(&text) {
            Ok(entry) => entries.push(entry),
            Err(e) => problems.push(format!("box {pid} has an unreadable entry: {e}")),
        }
    }
    entries.sort_by_key(|entry| entry.started_unix);
    Ok((entries, problems))
}

/// The pid a box directory is named by — the box's identity, the same one
/// `attach` and `stop` are given. `paths::box_dir` writes these names; this
/// is the only place that reads one back.
pub(crate) fn box_dir_pid(box_dir: &Path) -> Option<u32> {
    box_dir.file_name()?.to_str()?.parse().ok()
}

pub(crate) fn alive(pid: u32) -> bool {
    PathBuf::from("/proc").join(pid.to_string()).is_dir()
}

/// Removes a dead box's directory without making the caller wait: the
/// dir holds a whole root copy, and `ps`, `box` and the panel all scan
/// here. The O(1) rename makes it invisible at once — the new name is no
/// longer a pid, which is what `live_boxes` scans for — and the real
/// deletion runs detached.
fn reap(box_dir: &Path) {
    let trash = box_dir.with_extension(DEAD);
    if std::fs::rename(box_dir, &trash).is_err() {
        // Another scan got there first, or it is already gone.
        return;
    }
    image::discard_detached(&trash);
}

/// Writes a box's record host-side. The one writer, so a start, a reset
/// and a rename cannot disagree about what a record on disk is.
///
/// Atomically, because the panel reads this file once a second while it
/// draws: a reader must never see half of one. Then whatever an older
/// wormhole left in the home goes, so no copy the agent can edit stays
/// behind to be read by one.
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
