//! What wormhole records about a kept box, and which box a `wormhole box`
//! should be. The record never lives in the home: the home is the agent's
//! to write, and a record it could rewrite would let it pick the workspace
//! the next start mounts. It sits beside the lock, host-side.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::Resume;
use crate::table;

/// Where an older wormhole kept a box's record, relative to its home.
/// Read until that box's next start moves it host-side.
pub const LEGACY_RECORD: &str = ".wormhole/box.toml";

/// All a home from before boxes had ids holds: the workspace path. Still
/// read, as that workspace's first box.
pub const LEGACY_STAMP: &str = ".wormhole/workspace";

/// Unknown keys are ignored on purpose: wormhole is this file's only writer,
/// and a record that stops parsing is a box nobody can list or resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Taken from where the record was found, never written into it, so the two cannot disagree.
    #[serde(skip)]
    pub key: String,
    pub id: String,
    /// Where this box last ran.
    pub workspace: PathBuf,
    /// Every other workspace it has run in, most recent first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<PathBuf>,
    /// The role as the user typed it. `None`: the workspace's own manifest. One
    /// of several spellings, so it decides nothing where `source` is set.
    #[serde(default)]
    pub role: Option<String>,
    /// Where that role comes from: `dir:` and a canonical directory, or `repo:`
    /// and a URL. Decides which box a start resumes. `None` on a record older
    /// than sources, and on a box made from the workspace's own manifest.
    #[serde(default)]
    pub source: Option<String>,
    /// What you called this box. Never spellable as an id; see [`is_usable_alias`].
    #[serde(default)]
    pub alias: Option<String>,
    /// The manifest's `name`, for listings.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    /// Host-side SSH aliases granted to this box. `None` inherits defaults from
    /// `~/.config/wormhole/ssh.toml`; `Some(vec)` overrides defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_hosts: Option<Vec<String>>,
    pub created_unix: u64,
    pub started_unix: u64,
}

pub fn to_toml(record: &Record) -> Result<String, String> {
    toml::to_string(record).map_err(|e| format!("cannot serialize the box record: {e}"))
}

/// A record's text, read as the box `key` names.
pub fn parse(text: &str, key: &str) -> Result<Record, String> {
    toml::from_str(text)
        .map(|record: Record| Record {
            key: key.to_owned(),
            ..record.healed()
        })
        .map_err(|e| format!("box record is not valid: {}", e.message()))
}

impl Record {
    /// This record once the box has run in `here`: there first, and
    /// every other workspace kept once, most recent first.
    #[must_use]
    pub fn ran_in(mut self, here: &Path) -> Record {
        if self.workspace != here {
            let previous = std::mem::replace(&mut self.workspace, here.to_owned());
            self.earlier.retain(|workspace| workspace != here);
            self.earlier.insert(0, previous);
        }
        self
    }

    /// Every workspace this box has run in, the latest first.
    pub fn workspaces(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.workspace.as_path()).chain(self.earlier.iter().map(PathBuf::as_path))
    }

    /// Whether this box has ever run in `here`.
    #[must_use]
    pub fn serves(&self, here: &Path) -> bool {
        self.workspaces().any(|workspace| workspace == here)
    }

    /// An older wormhole wrote a start's name into `source` and the role's
    /// source into `alias`. A source is tagged (`dir:`/`repo:`) and a usable
    /// alias holds no `:`, so each value goes to the one field it can belong to.
    fn healed(mut self) -> Self {
        for value in [self.alias.take(), self.source.take()]
            .into_iter()
            .flatten()
        {
            if crate::source::is_source(&value) {
                self.source = Some(value);
            } else if is_usable_alias(&value) {
                self.alias = Some(value);
            }
        }
        self
    }
}

/// The record a home from before ids implies: the workspace it stamped, and
/// the id its directory name ends in. Zero times, so a listing sorts it last.
pub fn from_legacy(home: &Path, stamped: &str) -> Option<Record> {
    let key = home.file_name()?.to_str()?;
    let id = crate::paths::key_id(key)?.to_owned();
    let workspace = stamped.trim();
    if workspace.is_empty() {
        return None;
    }
    Some(Record {
        key: key.to_owned(),
        id,
        workspace: PathBuf::from(workspace),
        earlier: Vec::new(),
        role: None,
        source: None,
        alias: None,
        name: None,
        agent: None,
        ssh_hosts: None,
        created_unix: 0,
        started_unix: 0,
    })
}

/// A role name's characters, and never spellable as a box id: `wormhole
/// attach <twelve hex>` would name two things.
pub fn is_usable_alias(alias: &str) -> bool {
    crate::source::is_usable_name(alias) && !crate::paths::is_box_id(alias)
}

/// Twelve hex characters is an id and nothing else; anything else is an
/// alias. Takes two fields, not a record: a kept box and a running one carry
/// them on different types.
pub fn answers_to(id: &str, alias: Option<&str>, wanted: &str) -> bool {
    if crate::paths::is_box_id(wanted) {
        id == wanted
    } else {
        alias == Some(wanted)
    }
}

pub fn no_box_found(wanted: &str) -> String {
    format!("no box {wanted} on this host; `wormhole ps --all` lists the kept ones")
}

/// A box a lifecycle command is about to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub key: String,
    /// `None` for a box whose record is missing or corrupt: it must still be removable.
    pub record: Option<Record>,
}

/// The box `wanted` names, from any workspace. An id names one box, by its
/// home directory when no record can be read. An alias is looked for first
/// among boxes that ran `here`; two matches is a refusal that names both.
/// `keys` is every home directory the store holds.
pub fn target(
    records: &[Record],
    keys: &[String],
    here: &Path,
    wanted: &str,
) -> Result<Target, String> {
    let of = |record: &Record| Target {
        id: record.id.clone(),
        key: record.key.clone(),
        record: Some(record.clone()),
    };
    if crate::paths::is_box_id(wanted) {
        if let Some(record) = records.iter().find(|record| record.id == wanted) {
            return Ok(of(record));
        }
        return keys
            .iter()
            .find(|key| crate::paths::key_id(key) == Some(wanted))
            .map(|key| Target {
                id: wanted.to_owned(),
                key: key.clone(),
                record: None,
            })
            .ok_or_else(|| no_box_found(wanted));
    }
    let answering: Vec<&Record> = records
        .iter()
        .filter(|record| record.alias.as_deref() == Some(wanted))
        .collect();
    let ran_here: Vec<&Record> = answering
        .iter()
        .copied()
        .filter(|record| record.serves(here))
        .collect();
    match (ran_here.as_slice(), answering.as_slice()) {
        ([one], _) | ([], [one]) => Ok(of(one)),
        ([], []) => Err(no_box_found(wanted)),
        ([], many) | (many, _) => Err(format!(
            "{wanted} names boxes {}; use the id",
            many.iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>()
                .join(" and ")
        )),
    }
}

/// The box already answering to `alias`, when it is not `self_id`. One alias
/// names one box on this host.
pub fn alias_conflict<'a>(records: &'a [Record], alias: &str, self_id: &str) -> Option<&'a Record> {
    records
        .iter()
        .find(|record| record.alias.as_deref() == Some(alias) && record.id != self_id)
}

pub fn alias_taken(alias: &str, by: &str) -> String {
    format!("{alias} already names box {by}; `wormhole rename {by} <other>` frees the name")
}

/// The role a start is asking for. Two fields, because a record older than
/// sources has only the typed reference to match on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wanted<'a> {
    /// See [`Record::source`].
    pub source: Option<&'a str>,
    /// The reference as the user wrote it this time.
    pub typed: Option<&'a str>,
    /// The product this start will run. Two products of one role are two boxes.
    pub run: Option<&'a str>,
}

impl Record {
    /// A record with a source is judged on it alone; one older than sources, on
    /// the typed reference. A record with no product matches any product of
    /// that role.
    fn is_role(&self, wanted: Wanted<'_>) -> bool {
        let same_role = match self.source {
            Some(_) => self.source.as_deref() == wanted.source,
            None => self.role.as_deref() == wanted.typed,
        };
        same_role && self.is_product(wanted.run)
    }

    fn is_product(&self, wanted: Option<&str>) -> bool {
        match (self.agent.as_deref(), wanted) {
            (_, None) | (None, Some(_)) => true,
            (Some(have), Some(want)) => have == want,
        }
    }
}

/// In order of preference: this role's boxes that ran in `here`, most
/// recently used first; then, when the role resumes `anywhere`, its boxes
/// that ran elsewhere. The caller starts the first one it can claim: taking
/// the lock is the only race-free "is it running". From elsewhere only a box
/// with a known source is taken: a spelling is not proof of the same role.
pub fn resumable<'a>(
    records: &'a [Record],
    here: &Path,
    wanted: Wanted<'_>,
    resume: Resume,
) -> Vec<&'a Record> {
    let (mut found, mut elsewhere): (Vec<&Record>, Vec<&Record>) = records
        .iter()
        .filter(|record| record.is_role(wanted))
        .partition(|record| record.serves(here));
    found.sort_by(|a, b| recent(a, b));
    if resume == Resume::Anywhere && wanted.source.is_some() {
        elsewhere.retain(|record| record.source.is_some());
        elsewhere.sort_by(|a, b| recent(a, b));
        found.extend(elsewhere);
    }
    found
}

/// Most recently started first, then by id, so boxes that never ran still have one order.
fn recent(a: &Record, b: &Record) -> std::cmp::Ordering {
    b.started_unix
        .cmp(&a.started_unix)
        .then_with(|| a.id.cmp(&b.id))
}

/// A box made from a workspace's own manifest runs only there: its recipe is
/// that file. Asked before any recipe is read.
pub fn refused_elsewhere(record: &Record, here: &Path) -> Option<String> {
    (record.role.is_none() && record.source.is_none() && record.workspace != here).then(|| {
        format!(
            "box {} is made from {}'s own wormhole.toml, so it runs only there",
            record.id,
            record.workspace.display()
        )
    })
}

/// A box runs only as the recipe it was made from; `source` is the resolved
/// recipe's. A record older than sources is the one exception: the start
/// fills it in.
pub fn refused_as(record: &Record, source: Option<&str>) -> Option<String> {
    let id = &record.id;
    match (record.source.as_deref(), record.role.is_some(), source) {
        (Some(have), _, Some(asked)) if have == asked => None,
        (Some(have), _, Some(asked)) => Some(format!("box {id} runs {have}, not {asked}")),
        (Some(have), _, None) => Some(format!(
            "box {id} runs {have}, not this workspace's own wormhole.toml"
        )),
        (None, false, Some(asked)) => Some(format!(
            "box {id} is made from its workspace's own wormhole.toml, not {asked}"
        )),
        (None, false, None) | (None, true, _) => None,
    }
}

impl Record {
    /// The `--role` that starts this box again from anywhere: the directory of a
    /// local role, the ref typed for a repository one. `None` for a box made from
    /// its workspace's own manifest. A relative path in a record older than
    /// sources is relative to the workspace it was typed in.
    #[must_use]
    pub fn role_ref(&self) -> Option<String> {
        if let Some(dir) = self.source.as_deref().and_then(crate::source::dir_of) {
            return Some(dir.to_owned());
        }
        let typed = self.role.as_deref()?;
        match crate::source::names(typed) {
            crate::source::Names::Dir(path) if Path::new(path).is_relative() => {
                Some(self.workspace.join(path).display().to_string())
            }
            _ => Some(typed.to_owned()),
        }
    }
}

/// `here` when the box has run here, otherwise the latest workspace it ran in
/// that still exists. Never a directory it has not run in.
pub fn resume_in(
    record: &Record,
    here: &Path,
    exists: impl Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    if record.serves(here) && exists(here) {
        return Ok(here.to_owned());
    }
    record
        .workspaces()
        .find(|workspace| exists(workspace))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            format!(
                "no workspace box {id} ran in exists any more; \
                 `wormhole box --id {id}` in the one it should run in",
                id = record.id
            )
        })
}

/// The smallest ordinal this workspace has no box for: reused once a box's home is gone.
pub fn free_ordinal(taken: &[String], workspace: &Path) -> u32 {
    (0..)
        .find(|n| !taken.contains(&crate::paths::box_id(workspace, *n)))
        .unwrap_or(u32::MAX)
}

/// `running` is the pid running the box, when one is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub record: Record,
    pub running: Option<u32>,
}

/// A scan returns its problems, never prints them: the panel owns the terminal.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scan {
    pub boxes: Vec<Listing>,
    pub problems: Vec<String>,
}

/// The kept records, most recently used first, plus any running box with no
/// readable record, built from its registry entry.
pub fn scan(mut kept: Vec<Record>, live: &[crate::registry::Entry]) -> Vec<Listing> {
    let running: std::collections::BTreeMap<&str, u32> = live
        .iter()
        .map(|entry| (entry.box_id.as_str(), entry.pid))
        .collect();
    let recorded: std::collections::BTreeSet<&str> =
        kept.iter().map(|record| record.id.as_str()).collect();
    let unrecorded: Vec<Record> = live
        .iter()
        .filter(|entry| !recorded.contains(entry.box_id.as_str()))
        .map(Record::from_entry)
        .collect();
    kept.extend(unrecorded);
    kept.sort_by(recent);
    kept.into_iter()
        .map(|record| Listing {
            running: running.get(record.id.as_str()).copied(),
            record,
        })
        .collect()
}

impl Record {
    /// For a running box whose record cannot be read. Names no role: the entry carries none.
    fn from_entry(entry: &crate::registry::Entry) -> Record {
        Record {
            key: entry.key(),
            id: entry.box_id.clone(),
            workspace: entry.workspace.clone(),
            earlier: Vec::new(),
            role: None,
            source: None,
            alias: entry.alias.clone(),
            name: entry.name.clone(),
            agent: entry.agent.clone(),
            ssh_hosts: None,
            created_unix: entry.started_unix,
            started_unix: entry.started_unix,
        }
    }
}

pub fn listed<'a>(boxes: &'a [Listing], wanted: &str) -> Option<&'a Listing> {
    boxes
        .iter()
        .find(|listing| answers_to(&listing.record.id, listing.record.alias.as_deref(), wanted))
}

pub const NO_BOXES_YET: &str = "no boxes yet";
pub const NO_BOXES_RUNNING: &str = "no boxes running";

/// One workspace a box has run in, and what is true of it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub path: PathBuf,
    /// The one the box ran in last, and so the one a bare resume takes.
    pub latest: bool,
    /// The directory is gone. `gc` counts it towards proving the box dead.
    pub gone: bool,
}

impl Served {
    #[must_use]
    pub fn mark(&self) -> String {
        let marks = [(self.latest, "last used"), (self.gone, "gone")];
        let said: Vec<&str> = marks
            .iter()
            .filter_map(|(is, word)| is.then_some(*word))
            .collect();
        if said.is_empty() {
            return String::new();
        }
        format!("({})", said.join(", "))
    }
}

pub fn served(record: &Record, exists: &dyn Fn(&Path) -> bool) -> Vec<Served> {
    record
        .workspaces()
        .enumerate()
        .map(|(at, path)| Served {
            latest: at == 0,
            gone: !exists(path),
            path: path.to_owned(),
        })
        .collect()
}

/// The workspace list as `ps <id>` prints it.
pub fn served_block(list: &[Served]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|one| vec![one.path.display().to_string(), one.mark()])
        .collect();
    let mut block = String::from("workspaces:\n");
    for line in table::render(&rows).lines() {
        block.push_str(&format!("  {line}\n"));
    }
    block
}

/// One place a box could be started, and what is true of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub path: PathBuf,
    /// The one it ran in last: what a start with nobody choosing takes.
    pub latest: bool,
    /// The directory the panel was opened in.
    pub here: bool,
    /// Never run in. Starting here points the box's kept home at a tree it has
    /// not seen, so the screen says so.
    pub fresh: bool,
}

impl Choice {
    #[must_use]
    pub fn mark(&self) -> String {
        let marks = [
            (self.latest, "last used"),
            (self.here && !self.fresh, "here"),
            (self.fresh, "here, never run in"),
        ];
        let said: Vec<&str> = marks
            .iter()
            .filter_map(|(is, word)| is.then_some(*word))
            .collect();
        if said.is_empty() {
            return String::new();
        }
        format!("({})", said.join(", "))
    }

    #[must_use]
    pub fn line(&self) -> String {
        let mark = self.mark();
        if mark.is_empty() {
            return self.path.display().to_string();
        }
        format!("{}  {mark}", self.path.display())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    /// Every place it could start, the ones it has run in first.
    pub list: Vec<Choice>,
    /// Which of them the cursor starts on.
    pub at: usize,
}

pub fn resume_choices(record: &Record, here: &Path, exists: &dyn Fn(&Path) -> bool) -> Choices {
    let mut list: Vec<Choice> = record
        .workspaces()
        .filter(|workspace| exists(workspace))
        .enumerate()
        .map(|(at, workspace)| Choice {
            path: workspace.to_owned(),
            // Workspaces come latest first.
            latest: at == 0,
            here: workspace == here,
            fresh: false,
        })
        .collect();
    // Last, and marked: this adds a workspace. Offered only when
    // `refused_elsewhere` would not refuse the start.
    if !record.serves(here) && exists(here) && refused_elsewhere(record, here).is_none() {
        list.push(Choice {
            path: here.to_owned(),
            latest: false,
            here: true,
            fresh: true,
        });
    }
    // The cursor starts on what a start with nobody choosing would take.
    let at = list
        .iter()
        .position(|choice| choice.here && !choice.fresh)
        .or_else(|| list.iter().position(|choice| choice.latest))
        .unwrap_or(0);
    Choices { list, at }
}

/// Empty for no boxes: the caller says so in its own words.
pub fn list(boxes: &[Listing], now_unix: u64) -> String {
    table::render(&list_rows(boxes, now_unix))
}

/// The same table as cells, header first, for the panel to fit to its width.
pub fn list_rows(boxes: &[Listing], now_unix: u64) -> Vec<Vec<String>> {
    if boxes.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![list_header()];
    rows.extend(boxes.iter().map(|entry| list_row(entry, now_unix)));
    rows
}

#[must_use]
pub fn list_header() -> Vec<String> {
    [
        "ID",
        "NAME",
        // Its own column, not folded into NAME: several boxes share a
        // manifest's name, and an alias names exactly one.
        "ALIAS",
        "STATE",
        "ROLE",
        "AGENT",
        "LAST USED",
        "WORKSPACE",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// One box as a row of cells, in the columns [`list_header`] names.
#[must_use]
pub fn list_row(entry: &Listing, now_unix: u64) -> Vec<String> {
    let record = &entry.record;
    vec![
        record.id.clone(),
        table::or_dash(record.name.as_deref()),
        table::or_dash(record.alias.as_deref()),
        match entry.running {
            Some(pid) => format!("running {pid}"),
            None => "idle".to_owned(),
        },
        table::or_dash(record.role.as_deref()),
        table::or_dash(record.agent.as_deref()),
        match record.started_unix {
            0 => "never".to_owned(),
            started => table::age(now_unix.saturating_sub(started)),
        },
        match record.earlier.len() {
            0 => record.workspace.display().to_string(),
            more => format!("{} +{more}", record.workspace.display()),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, workspace: &str, role: Option<&str>, started: u64) -> Record {
        Record {
            key: crate::paths::box_key(Path::new(workspace), id),
            id: id.to_owned(),
            workspace: PathBuf::from(workspace),
            earlier: Vec::new(),
            role: role.map(str::to_owned),
            source: None,
            alias: None,
            name: None,
            agent: Some("claude".to_owned()),
            ssh_hosts: None,
            created_unix: 1,
            started_unix: started,
        }
    }

    /// A role box that ran in `workspace`, and before that in `earlier`.
    fn served_by(workspace: &str, earlier: &[&str]) -> Record {
        Record {
            earlier: earlier.iter().map(PathBuf::from).collect(),
            source: Some("dir:/roles/alphaca".to_owned()),
            ..record("a3f9c1e40b2d", workspace, Some("alphaca"), 10)
        }
    }

    /// Everything but `gone` is there.
    fn all_but(gone: &[&str]) -> impl Fn(&Path) -> bool {
        let gone: Vec<PathBuf> = gone.iter().map(PathBuf::from).collect();
        move |path: &Path| !gone.iter().any(|missing| missing == path)
    }

    #[test]
    fn every_workspace_a_box_served_is_listed_newest_first_and_marked() {
        let record = served_by("/w/a", &["/w/b", "/w/c"]);
        for (case, gone, marks) in [
            ("an older one gone", "/w/c", ["(last used)", "", "(gone)"]),
            (
                "the last used one gone",
                "/w/a",
                ["(last used, gone)", "", ""],
            ),
        ] {
            let said: Vec<(String, String)> = served(&record, &all_but(&[gone]))
                .iter()
                .map(|one| (one.path.display().to_string(), one.mark()))
                .collect();
            let expected = ["/w/a", "/w/b", "/w/c"]
                .into_iter()
                .zip(marks)
                .map(|(path, mark)| (path.to_owned(), mark.to_owned()))
                .collect::<Vec<_>>();
            assert_eq!(said, expected, "{case}");
        }
    }

    #[test]
    fn the_block_names_every_workspace_and_nothing_names_none() {
        let record = served_by("/w/a", &["/w/b"]);
        let block = served_block(&served(&record, &all_but(&["/w/b"])));
        assert!(block.contains("workspaces:"), "{block}");
        assert!(block.contains("/w/a  (last used)"), "{block}");
        assert!(block.contains("/w/b  (gone)"), "{block}");
        assert_eq!(served_block(&[]), "");
    }

    #[test]
    fn the_resume_choices_offer_where_the_box_ran_and_here_only_when_it_may_start_here() {
        let cases = [
            (
                "a gone workspace is left out",
                served_by("/w/a", &["/w/b", "/w/c"]),
                "/w/a",
                &["/w/b"][..],
                &["/w/a  (last used, here)", "/w/c"][..],
                0,
            ),
            (
                "here is offered last to a role box that never ran here",
                served_by("/w/a", &[]),
                "/w/new",
                &[][..],
                &["/w/a  (last used)", "/w/new  (here, never run in)"][..],
                0,
            ),
            (
                "here is never offered to a box made from a workspace's own manifest",
                record("a3f9c1e40b2d", "/w/a", None, 10),
                "/w/new",
                &[][..],
                &["/w/a  (last used)"][..],
                0,
            ),
            (
                "here is not offered when it does not exist",
                served_by("/w/a", &[]),
                "/w/new",
                &["/w/new"][..],
                &["/w/a  (last used)"][..],
                0,
            ),
            (
                "a workspace it ran in that is also here says so",
                served_by("/w/a", &["/w/b"]),
                "/w/b",
                &[][..],
                &["/w/a  (last used)", "/w/b  (here)"][..],
                1,
            ),
        ];
        for (case, record, here, gone, lines, at) in cases {
            let choices = resume_choices(&record, Path::new(here), &all_but(gone));
            let said: Vec<String> = choices.list.iter().map(Choice::line).collect();
            assert_eq!(said, lines, "{case}");
            assert_eq!(choices.at, at, "{case}");
        }
    }

    #[test]
    fn the_cursor_starts_where_a_start_with_nobody_choosing_would_go() {
        let record = served_by("/w/a", &["/w/b", "/w/c"]);
        for here in ["/w/a", "/w/b", "/w/c"] {
            let choices = resume_choices(&record, Path::new(here), &all_but(&[]));
            assert_eq!(
                choices.list[choices.at].path,
                resume_in(&record, Path::new(here), |_| true).expect("somewhere"),
                "from {here}"
            );
        }
        // From a tree it has never served, on the latest it has.
        let choices = resume_choices(&record, Path::new("/w/new"), &all_but(&[]));
        assert_eq!(choices.list[choices.at].path, PathBuf::from("/w/a"));
        assert!(!choices.list[choices.at].fresh, "never the new one");
    }

    #[test]
    fn a_listing_row_says_what_each_box_is_doing() {
        const NOW: u64 = 160;
        let cases = [
            (
                "running, and ran in one more workspace",
                Listing {
                    record: served_by("/w/a", &["/w/b"]),
                    running: Some(7),
                },
                [
                    "a3f9c1e40b2d",
                    "-",
                    "-",
                    "running 7",
                    "alphaca",
                    "claude",
                    "2m",
                    "/w/a +1",
                ],
            ),
            (
                "idle",
                Listing {
                    record: record("ba9876543210", "/w/proj", Some("alphaca"), 100),
                    running: None,
                },
                [
                    "ba9876543210",
                    "-",
                    "-",
                    "idle",
                    "alphaca",
                    "claude",
                    "1m",
                    "/w/proj",
                ],
            ),
            (
                "never ran",
                Listing {
                    record: record("0123456789ab", "/w", None, 0),
                    running: None,
                },
                [
                    "0123456789ab",
                    "-",
                    "-",
                    "idle",
                    "-",
                    "claude",
                    "never",
                    "/w",
                ],
            ),
        ];
        for (case, listing, cells) in &cases {
            assert_eq!(list_row(listing, NOW), cells, "{case}");
        }
        let listings: Vec<Listing> = cases
            .iter()
            .map(|(_, listing, _)| listing.clone())
            .collect();
        let mut rows = vec![list_header()];
        rows.extend(
            cases
                .iter()
                .map(|(_, _, cells)| cells.map(str::to_owned).to_vec()),
        );
        assert_eq!(list(&listings, NOW), table::render(&rows));
    }

    fn called(mut record: Record, alias: &str) -> Record {
        record.alias = Some(alias.to_owned());
        record
    }

    #[test]
    fn a_box_is_named_by_its_id_or_its_alias_from_any_workspace() {
        let api = |id: &str, workspace: &str| called(record(id, workspace, None, 1), "api");
        let cases = [
            (
                "its id",
                vec![api("0123456789ab", "/w")],
                vec![],
                "0123456789ab",
                Ok("0123456789ab"),
            ),
            (
                "its alias",
                vec![api("0123456789ab", "/w")],
                vec![],
                "api",
                Ok("0123456789ab"),
            ),
            (
                "an alias nobody has",
                vec![api("0123456789ab", "/w")],
                vec![],
                "web",
                Err(vec!["no box web"]),
            ),
            (
                "its id, from another workspace",
                vec![api("0123456789ab", "/other")],
                vec![],
                "0123456789ab",
                Ok("0123456789ab"),
            ),
            (
                "its alias, from another workspace",
                vec![api("0123456789ab", "/other")],
                vec![],
                "api",
                Ok("0123456789ab"),
            ),
            (
                "an alias on a box that ran here wins over one elsewhere",
                vec![api("aaaaaaaaaaaa", "/other"), api("bbbbbbbbbbbb", "/w")],
                vec![],
                "api",
                Ok("bbbbbbbbbbbb"),
            ),
            (
                "an alias two boxes elsewhere answer to is refused naming both",
                vec![api("aaaaaaaaaaaa", "/a"), api("bbbbbbbbbbbb", "/b")],
                vec![],
                "api",
                Err(vec!["aaaaaaaaaaaa", "bbbbbbbbbbbb"]),
            ),
            (
                "only an id reaches a box that has no record",
                vec![],
                vec!["proj-0123456789ab".to_owned()],
                "api",
                Err(vec!["no box api"]),
            ),
        ];
        for (case, records, keys, wanted, expected) in cases {
            let found = target(&records, &keys, Path::new("/w"), wanted).map(|found| found.id);
            match (found, expected) {
                (Ok(id), Ok(want)) => assert_eq!(id, want, "{case}"),
                (Err(refused), Err(parts)) => {
                    for part in parts {
                        assert!(refused.contains(part), "{case}: {refused}");
                    }
                }
                (found, _) => panic!("{case}: {found:?}"),
            }
        }
    }

    #[test]
    fn a_box_whose_record_cannot_be_read_is_still_named_by_its_directory() {
        let keys = ["proj-0123456789ab".to_owned()];
        let found = target(&[], &keys, Path::new("/w"), "0123456789ab").expect("a target");
        assert_eq!(found.id, "0123456789ab");
        assert_eq!(found.key, "proj-0123456789ab");
        assert_eq!(found.record, None);
    }

    #[test]
    fn a_box_with_a_record_is_targeted_by_the_record_it_has() {
        let records = [called(record("0123456789ab", "/w", None, 1), "api")];
        let found = target(&records, &[], Path::new("/w"), "api").expect("a target");
        assert_eq!(found.key, "w-0123456789ab");
        assert_eq!(
            found.record.expect("the record").alias.as_deref(),
            Some("api")
        );
    }

    #[test]
    fn a_name_another_box_holds_anywhere_is_a_conflict_and_the_box_itself_is_not() {
        let records = [
            called(record("0123456789ab", "/other", None, 1), "api"),
            record("0123456789ac", "/w", None, 1),
        ];
        assert_eq!(
            alias_conflict(&records, "api", "0123456789ac").map(|r| r.id.as_str()),
            Some("0123456789ab")
        );
        // Its own name is not a conflict with itself.
        assert_eq!(alias_conflict(&records, "api", "0123456789ab"), None);
    }

    #[test]
    fn the_two_forms_are_told_apart_by_the_string_alone() {
        assert!(answers_to("0123456789ab", None, "0123456789ab"));
        assert!(answers_to("0123456789ab", Some("api"), "api"));
        // A word is never read as an id.
        assert!(!answers_to("0123456789ab", None, "api"));
        // And twelve hex characters is never read as an alias.
        assert!(!answers_to(
            "aabbccddeeff",
            Some("0123456789ab"),
            "0123456789ab"
        ));
    }

    #[test]
    fn an_alias_may_not_be_spellable_as_an_id() {
        assert!(is_usable_alias("api"));
        assert!(is_usable_alias("feature-a"));
        assert!(!is_usable_alias("0123456789ab"));
        assert!(!is_usable_alias("a/b"));
        assert!(!is_usable_alias(""));
    }

    /// A start that names a role only by what was typed: all a record older
    /// than sources can be matched on.
    fn typed(reference: &str) -> Wanted<'_> {
        Wanted {
            source: None,
            typed: Some(reference),
            run: None,
        }
    }

    /// The same record with a source.
    fn from(mut record: Record, source: &str) -> Record {
        record.source = Some(source.to_owned());
        record
    }

    #[test]
    fn a_start_resumes_only_the_boxes_of_its_role_and_product() {
        fn asked(
            source: &'static str,
            typed: &'static str,
            run: Option<&'static str>,
        ) -> Wanted<'static> {
            Wanted {
                source: Some(source),
                typed: Some(typed),
                run,
            }
        }
        let sourced =
            |id: &str, role: &str, source: &str| from(record(id, "/w", Some(role), 100), source);
        let product = |id: &str, agent: Option<&str>, started: u64| Record {
            agent: agent.map(str::to_owned),
            started_unix: started,
            ..sourced(id, "alphaca", "/w/roles/alphaca")
        };
        let alphaca = "/w/roles/alphaca";
        let cases: [(&str, Vec<Record>, Wanted<'static>, &[&str]); 11] = [
            (
                "the installed name of a role resumes its box",
                vec![sourced("a", "./roles/alphaca", alphaca)],
                asked(alphaca, "alphaca", None),
                &["a"],
            ),
            (
                "a relative path to the role resumes its box",
                vec![sourced("a", "./roles/alphaca", alphaca)],
                asked(alphaca, "./roles/alphaca", None),
                &["a"],
            ),
            (
                "an absolute path to the role resumes its box",
                vec![sourced("a", "./roles/alphaca", alphaca)],
                asked(alphaca, "/w/roles/alphaca", None),
                &["a"],
            ),
            (
                "the same name installed from another place is another role",
                vec![sourced("a", "alphaca", "/w/roles/a")],
                asked("/w/roles/b", "alphaca", None),
                &[],
            ),
            (
                "a record older than sources matches on what was typed",
                vec![record("a", "/w", Some("alphaca"), 100)],
                asked(alphaca, "alphaca", None),
                &["a"],
            ),
            (
                "a role pinned to another commit resumes the box it was working in",
                vec![sourced(
                    "a",
                    "github:you/r@1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e",
                    "https://github.com/you/r",
                )],
                asked(
                    "https://github.com/you/r",
                    "github:you/r@0000000000000000000000000000000000000000",
                    None,
                ),
                &["a"],
            ),
            (
                "another product of the role is another box",
                vec![
                    product("a", Some("claude"), 100),
                    product("b", Some("grok"), 100),
                ],
                asked(alphaca, "alphaca", Some("grok")),
                &["b"],
            ),
            (
                "no product asked resumes either, the newer first",
                vec![
                    product("a", Some("claude"), 100),
                    product("b", Some("grok"), 200),
                ],
                asked(alphaca, "alphaca", None),
                &["b", "a"],
            ),
            (
                "a record older than products resumes for the product now asked",
                vec![product("a", None, 100)],
                asked(alphaca, "alphaca", Some("grok")),
                &["a"],
            ),
            (
                "a role typed differently is another role",
                vec![
                    record("a", "/w", Some("alphaca"), 100),
                    record("b", "/w", None, 100),
                ],
                typed("alphaca-java"),
                &[],
            ),
            (
                "the workspace's own manifest resumes only its own boxes",
                vec![
                    record("a", "/w", Some("alphaca"), 100),
                    record("b", "/w", None, 100),
                ],
                Wanted::default(),
                &["b"],
            ),
        ];
        for (case, records, wanted, expected) in cases {
            let found = resumable(&records, Path::new("/w"), wanted, Resume::Here);
            assert_eq!(ids(&found), expected, "{case}");
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let mut written = record("0123456789ab", "/w/proj", Some("alphaca"), 100);
        written.earlier = vec![PathBuf::from("/w/other")];
        let text = to_toml(&written).expect("toml");
        for (case, extra) in [
            ("as written", ""),
            ("carrying a key this version dropped", "member = \"ship\"\n"),
        ] {
            assert_eq!(
                parse(&format!("{text}{extra}"), &written.key),
                Ok(written.clone()),
                "{case}"
            );
        }
    }

    #[test]
    fn the_key_comes_from_where_the_record_was_found_not_from_its_text() {
        let written = record("0123456789ab", "/w/proj", None, 100);
        let text = to_toml(&written).expect("toml");
        assert!(!text.contains("key"), "{text}");
        assert_eq!(
            parse(&text, "elsewhere-0123456789ab").expect("parses").key,
            "elsewhere-0123456789ab"
        );
    }

    #[test]
    fn running_in_a_workspace_puts_it_first_and_keeps_the_rest_once() {
        let mut kept = record("0123456789ab", "/a", Some("alphaca"), 100);
        kept.earlier = vec![PathBuf::from("/b")];
        let moved = kept.ran_in(Path::new("/b"));
        assert_eq!(moved.workspace, PathBuf::from("/b"));
        assert_eq!(moved.earlier, [PathBuf::from("/a")]);
        let again = moved.clone().ran_in(Path::new("/b"));
        assert_eq!(again, moved);
        assert!(again.serves(Path::new("/a")));
        assert!(!again.serves(Path::new("/c")));
    }

    #[test]
    fn a_record_written_with_name_and_identity_swapped_reads_back_the_right_way_round() {
        let mut swapped = record("0123456789ab", "/w", Some("./roles/a"), 100);
        swapped.alias = Some("dir:/w/roles/a".to_owned());
        swapped.source = Some("api".to_owned());
        let healed = parse(&to_toml(&swapped).expect("toml"), "w-0123456789ab").expect("parses");
        assert_eq!(healed.alias.as_deref(), Some("api"));
        assert_eq!(healed.source.as_deref(), Some("dir:/w/roles/a"));

        let mut unnamed = record("0123456789ab", "/w", Some("r"), 100);
        unnamed.alias = Some("repo:https://example.test/r".to_owned());
        let healed = parse(&to_toml(&unnamed).expect("toml"), "w-0123456789ab").expect("parses");
        assert_eq!(healed.alias, None);
        assert_eq!(
            healed.source.as_deref(),
            Some("repo:https://example.test/r")
        );

        let mut named_only = record("0123456789ab", "/w", None, 100);
        named_only.source = Some("api".to_owned());
        let healed = parse(&to_toml(&named_only).expect("toml"), "w-0123456789ab").expect("parses");
        assert_eq!(healed.alias.as_deref(), Some("api"));
        assert_eq!(healed.source, None);

        let right = from(
            called(record("0123456789ab", "/w", None, 1), "api"),
            "dir:/r",
        );
        assert_eq!(
            parse(&to_toml(&right).expect("toml"), "w-0123456789ab"),
            Ok(right)
        );
    }

    #[test]
    fn an_unreadable_record_is_refused_rather_than_guessed_at() {
        assert!(parse("id = 4\n", "w-0123456789ab").is_err());
        assert!(parse("", "w-0123456789ab").is_err());
    }

    #[test]
    fn a_home_from_before_box_ids_is_adopted_as_its_first_box() {
        let workspace = Path::new("/home/me/proj");
        let id = crate::paths::box_id(workspace, 0);
        let home = PathBuf::from(format!("/data/wormhole/homes/proj-{id}"));
        let found = from_legacy(&home, "/home/me/proj\n").expect("adopted");
        assert_eq!(found.id, id);
        assert_eq!(found.workspace, workspace);
        assert_eq!(found.started_unix, 0);
    }

    #[test]
    fn a_directory_that_is_not_a_home_is_not_adopted() {
        assert_eq!(from_legacy(Path::new("/data/homes/junk"), "/w"), None);
        assert_eq!(
            from_legacy(Path::new("/data/homes/proj-0123456789ab"), "  \n"),
            None
        );
    }

    #[test]
    fn the_most_recently_used_box_is_resumed_first() {
        let records = [
            record("a", "/w", Some("alphaca"), 100),
            record("b", "/w", Some("alphaca"), 300),
            record("c", "/w", Some("alphaca"), 200),
        ];
        let order: Vec<&str> = resumable(&records, Path::new("/w"), typed("alphaca"), Resume::Here)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(order, ["b", "c", "a"]);
    }

    #[test]
    fn boxes_that_never_ran_still_have_one_order() {
        let records = [record("b", "/w", None, 0), record("a", "/w", None, 0)];
        let order: Vec<&str> =
            resumable(&records, Path::new("/w"), Wanted::default(), Resume::Here)
                .iter()
                .map(|r| r.id.as_str())
                .collect();
        assert_eq!(order, ["a", "b"]);
    }

    const ALPHACA: Wanted<'static> = Wanted {
        source: Some("dir:/roles/alphaca"),
        typed: Some("alphaca"),
        run: None,
    };

    fn role_box(id: &str, workspace: &str, started: u64) -> Record {
        from(
            record(id, workspace, Some("alphaca"), started),
            "dir:/roles/alphaca",
        )
    }

    fn ids<'a>(records: &[&'a Record]) -> Vec<&'a str> {
        records.iter().map(|record| record.id.as_str()).collect()
    }

    #[test]
    fn a_role_that_resumes_anywhere_takes_its_box_from_another_workspace() {
        let records = [role_box("a", "/other", 100)];
        let here = Path::new("/w");
        assert_eq!(
            ids(&resumable(&records, here, ALPHACA, Resume::Anywhere)),
            ["a"]
        );
        assert!(resumable(&records, here, ALPHACA, Resume::Here).is_empty());
    }

    #[test]
    fn a_box_that_ran_here_is_resumed_before_a_newer_one_from_elsewhere() {
        let mut older = role_box("a", "/elsewhere", 100);
        older.earlier = vec![PathBuf::from("/w")];
        let records = [role_box("b", "/other", 300), older];
        assert_eq!(
            ids(&resumable(
                &records,
                Path::new("/w"),
                ALPHACA,
                Resume::Anywhere
            )),
            ["a", "b"]
        );
    }

    #[test]
    fn a_box_made_from_a_workspace_manifest_is_never_resumed_elsewhere() {
        let records = [record("a", "/other", None, 100)];
        let found = resumable(
            &records,
            Path::new("/w"),
            Wanted::default(),
            Resume::Anywhere,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_box_elsewhere_that_matches_only_by_the_typed_name_is_never_resumed() {
        let records = [
            role_box("b", "/other", 50),
            record("a", "/other", Some("alphaca"), 100),
        ];
        assert_eq!(
            ids(&resumable(
                &records,
                Path::new("/w"),
                ALPHACA,
                Resume::Anywhere
            )),
            ["b"]
        );
    }

    #[test]
    fn a_box_older_than_sources_runs_as_the_role_that_starts_it() {
        let older = record("0123456789ab", "/a", Some("alphaca"), 1);
        for asked in [ALPHACA.source, Some("dir:/roles/java"), None] {
            assert_eq!(refused_as(&older, asked), None, "{asked:?}");
        }
    }

    #[test]
    fn a_role_box_named_from_another_workspace_runs_there_as_its_own_role_only() {
        let kept = role_box("0123456789ab", "/a", 1);
        assert_eq!(refused_elsewhere(&kept, Path::new("/w")), None);
        assert_eq!(refused_as(&kept, ALPHACA.source), None);
        let refused = refused_as(&kept, Some("dir:/roles/java")).expect("refused");
        assert!(refused.contains("dir:/roles/alphaca"), "{refused}");
        assert!(refused.contains("dir:/roles/java"), "{refused}");
        assert!(refused_as(&kept, None).is_some());
    }

    #[test]
    fn a_box_made_from_a_workspace_manifest_runs_only_there() {
        let kept = record("0123456789ab", "/a", None, 1);
        let refused = refused_elsewhere(&kept, Path::new("/w")).expect("refused");
        assert!(refused.contains("/a"), "{refused}");
        assert_eq!(refused_elsewhere(&kept, Path::new("/a")), None);
        assert_eq!(refused_as(&kept, None), None);
        assert!(refused_as(&kept, ALPHACA.source).is_some());
    }

    #[test]
    fn a_box_names_its_own_role_whatever_was_typed_and_where() {
        let local = from(
            record("a", "/w", Some("./roles/alphaca"), 1),
            "dir:/w/roles/alphaca",
        );
        assert_eq!(local.role_ref().as_deref(), Some("/w/roles/alphaca"));
        let fetched = from(
            record("a", "/w", Some("github:you/r@abc"), 1),
            "repo:https://github.com/you/r",
        );
        assert_eq!(fetched.role_ref().as_deref(), Some("github:you/r@abc"));
        let older = record("a", "/w", Some("./roles/alphaca"), 1);
        assert_eq!(older.role_ref().as_deref(), Some("/w/./roles/alphaca"));
        assert_eq!(
            record("a", "/w", Some("alphaca"), 1).role_ref().as_deref(),
            Some("alphaca")
        );
        assert_eq!(record("a", "/w", None, 1).role_ref(), None);
    }

    #[test]
    fn the_panel_resumes_a_box_here_only_where_it_has_run() {
        let mut kept = role_box("0123456789ab", "/b", 1);
        kept.earlier = vec![PathBuf::from("/a")];
        let all = |_: &Path| true;
        assert_eq!(
            resume_in(&kept, Path::new("/a"), all),
            Ok(PathBuf::from("/a"))
        );
        assert_eq!(
            resume_in(&kept, Path::new("/home/me"), all),
            Ok(PathBuf::from("/b"))
        );
        let only_a = |path: &Path| path == Path::new("/a");
        assert_eq!(
            resume_in(&kept, Path::new("/home/me"), only_a),
            Ok(PathBuf::from("/a"))
        );
        let refused = resume_in(&kept, Path::new("/home/me"), |_| false).unwrap_err();
        assert!(
            refused.contains("wormhole box --id 0123456789ab"),
            "{refused}"
        );
    }

    #[test]
    fn the_first_free_ordinal_is_the_smallest_one_and_a_freed_one_is_used_again() {
        let workspace = Path::new("/w/proj");
        for (case, taken, free) in [
            ("none taken", &[][..], 0),
            ("the first three taken", &[0, 1, 2][..], 3),
            ("one freed by a removed home", &[0, 2][..], 1),
        ] {
            let taken: Vec<String> = taken
                .iter()
                .map(|n| crate::paths::box_id(workspace, *n))
                .collect();
            assert_eq!(free_ordinal(&taken, workspace), free, "{case}");
        }
    }

    fn entry(id: &str, pid: u32, started: u64) -> crate::registry::Entry {
        crate::registry::Entry {
            pid,
            box_id: id.to_owned(),
            key: None,
            workspace: PathBuf::from("/w/proj"),
            image: "/data/img".to_owned(),
            agent: Some("claude".to_owned()),
            name: Some("architect".to_owned()),
            alias: Some("api".to_owned()),
            started_unix: started,
        }
    }

    #[test]
    fn a_scan_pairs_every_kept_box_with_the_pid_running_it() {
        let kept = vec![
            record("aaaaaaaaaaaa", "/w/proj", None, 100),
            record("bbbbbbbbbbbb", "/w/proj", None, 300),
        ];
        let boxes = scan(kept, &[entry("aaaaaaaaaaaa", 4242, 100)]);
        let ids: Vec<(&str, Option<u32>)> = boxes
            .iter()
            .map(|b| (b.record.id.as_str(), b.running))
            .collect();
        assert_eq!(ids, [("bbbbbbbbbbbb", None), ("aaaaaaaaaaaa", Some(4242))]);
    }

    #[test]
    fn a_running_box_with_no_readable_record_is_still_listed() {
        let boxes = scan(Vec::new(), &[entry("aaaaaaaaaaaa", 4242, 100)]);
        assert_eq!(boxes.len(), 1);
        let shown = &boxes[0];
        assert_eq!(shown.running, Some(4242));
        assert_eq!(shown.record.id, "aaaaaaaaaaaa");
        assert_eq!(shown.record.alias.as_deref(), Some("api"));
        assert_eq!(shown.record.name.as_deref(), Some("architect"));
        assert_eq!(shown.record.workspace, PathBuf::from("/w/proj"));
        assert_eq!(shown.record.started_unix, 100);
    }
}
