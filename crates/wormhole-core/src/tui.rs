//! What the terminal screens decide: what a key means on which screen,
//! which rows and notes a screen shows, and the words on them. Where each
//! part lands on a terminal is the binary's to lay out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::home::{self, Listing, Scan};
use crate::manifest::Manifest;

/// What a row or a line means, for a renderer that can say so with
/// colour. Every tone is also said in words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    /// Absent, or nothing to say.
    Dim,
    /// Running, ready, proven.
    Good,
    /// Gone, refused, broken.
    Bad,
}

/// Which end of a text survives where it does not fit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Keeps {
    #[default]
    Start,
    /// A path is told apart by its end, and a line being typed grows there.
    End,
}

/// How a column gives way on a terminal too narrow for the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Stays whole for as long as anything else can give way.
    Fixed,
    /// Takes the width the others leave, and is cut to it.
    Flex(Keeps),
    /// Goes, the lowest number first.
    Drop(u8),
}

impl Fit {
    /// Which end of a cell of such a column survives a cut.
    #[must_use]
    pub fn keeps(self) -> Keeps {
        match self {
            Fit::Flex(keeps) => keeps,
            Fit::Fixed | Fit::Drop(_) => Keeps::Start,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Empty on a list that has no row of titles.
    pub title: String,
    pub fit: Fit,
}

impl Column {
    fn new(title: &str, fit: Fit) -> Column {
        Column {
            title: title.to_owned(),
            fit,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<String>,
    pub tone: Tone,
}

/// One line about the row the cursor is on: a name and what it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detail {
    pub name: &'static str,
    pub value: String,
    pub keeps: Keeps,
    pub tone: Tone,
}

impl Detail {
    fn said(name: &'static str, value: impl Into<String>) -> Detail {
        Detail {
            name,
            value: value.into(),
            ..Detail::default()
        }
    }

    fn path(name: &'static str, value: impl Into<String>) -> Detail {
        Detail {
            keeps: Keeps::End,
            ..Detail::said(name, value)
        }
    }

    fn or_dash(name: &'static str, value: Option<&str>) -> Detail {
        match value {
            Some(value) => Detail::said(name, value),
            None => Detail::said(name, "-").toned(Tone::Dim),
        }
    }

    fn toned(self, tone: Tone) -> Detail {
        Detail { tone, ..self }
    }
}

/// One keycap and what pressing it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub cap: &'static str,
    pub does: &'static str,
}

/// Why a line is on the screen. A refusal and a report must not look the
/// same, and a question must not look like either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Refusal,
    Question,
    Busy,
}

/// What the last key came to, or what the next one has to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub level: Level,
}

/// A list on a screen: which rows, columns and lines exist and what they
/// say. Which of them a terminal has room for is the renderer's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListView {
    pub heading: String,
    pub columns: Vec<Column>,
    /// Every row the filter leaves, not only the ones that fit.
    pub rows: Vec<Row>,
    /// Index into `rows`.
    pub selected: Option<usize>,
    /// What to say when there are no rows.
    pub empty: String,
    /// One line under the table: a total, a verdict.
    pub summary: Option<String>,
    pub detail: Vec<Detail>,
    /// What could not be read. Drawn, never printed over the screen.
    pub notices: Vec<String>,
    pub note: Option<Note>,
    pub hints: Vec<Hint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View<'a> {
    List(ListView),
    /// A text to read, from its drawn line `at` on. Lines are counted as
    /// the renderer wraps them, so `at` may lie past the end.
    Text {
        text: &'a str,
        at: usize,
        hints: Vec<Hint>,
    },
}

/// What only the renderer knows about the last draw, and a key needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    /// How many rows a screenful is.
    pub page: usize,
    /// The furthest drawn line a text can be scrolled to.
    pub last: usize,
}

/// What a press came to on a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step<T> {
    Stay,
    /// Show this text, then come back to this screen.
    Read(String),
    /// The screen is over, with this to show for it.
    Done(T),
}

/// One screen: what it shows, and what a press does to it.
pub trait Screen {
    type Done;

    fn view(&self) -> View<'_>;

    fn update(&mut self, press: Press, seen: Seen) -> Step<Self::Done>;

    /// A second went by with no key.
    fn idle(&mut self) {}

    /// How long to wait with no key before calling [`Screen::idle`] again.
    fn idle_after(&self) -> std::time::Duration {
        std::time::Duration::from_secs(1)
    }
}

/// How many unreadable things the panel names before it counts the rest.
const PROBLEMS_SHOWN: usize = 5;

/// Which screens a binding belongs to, one bit each: most keys belong to
/// several, and `r` means one thing on the box list and another on the
/// host tab.
mod on {
    pub const BOXES: u16 = 1 << 0;
    pub const ROLES: u16 = 1 << 1;
    pub const STORE: u16 = 1 << 2;
    pub const SECRETS: u16 = 1 << 3;
    pub const SSH: u16 = 1 << 4;
    pub const DOCTOR: u16 = 1 << 5;
    /// A list to pick one thing from.
    pub const PICK: u16 = 1 << 6;
    /// A block of text with something to agree to.
    pub const CONFIRM: u16 = 1 << 7;
    /// A block of text with nothing to agree to.
    pub const MESSAGE: u16 = 1 << 8;
    /// What a start can be told, a line each.
    pub const FORM: u16 = 1 << 9;
    /// One line being typed. Every letter is text, so it is in no group.
    pub const ASK: u16 = 1 << 10;
    /// A multi-select checklist (space toggles, enter applies).
    pub const CHECK: u16 = 1 << 11;

    pub const TABS: u16 = BOXES | ROLES | STORE | SECRETS | SSH | DOCTOR;
    /// Every screen with a cursor on rows.
    pub const LISTS: u16 = TABS | PICK | FORM | CHECK;
    pub const PAGES: u16 = CONFIRM | MESSAGE;
    pub const EVERY: u16 = LISTS | PAGES;
}

/// What the terminal reported. Which command a character is depends on
/// the screen: a filter being typed is spelled with the letters the
/// commands are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Typed(char),
    Enter,
    Escape,
    Backspace,
    Tab,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// One key, where it works, and what it does there. The hints, the keys
/// page and the decoding all read this one table, so a keycap on a screen
/// is a key that screen answers to.
struct Binding {
    cap: &'static str,
    press: Press,
    key: Key,
    does: &'static str,
    on: u16,
    /// Whether it is on the hint line, or only on the keys page.
    hinted: bool,
}

const fn bind(cap: &'static str, press: Press, key: Key, does: &'static str, on: u16) -> Binding {
    Binding {
        cap,
        press,
        key,
        does,
        on,
        hinted: true,
    }
}

const fn quiet(cap: &'static str, press: Press, key: Key, does: &'static str, on: u16) -> Binding {
    Binding {
        hinted: false,
        ..bind(cap, press, key, does, on)
    }
}

use on::{
    ASK, BOXES, CHECK, CONFIRM, DOCTOR, EVERY, FORM, LISTS, PAGES, PICK, ROLES, SECRETS, SSH,
    STORE, TABS,
};

/// In the order the hint line shows them, which is the order it loses
/// their words in.
const BINDINGS: &[Binding] = &[
    // Moving is hinted where it is all a screen is for, and quiet where
    // the hint line is for the keys that are this screen's own.
    bind("k", Press::Typed('k'), Key::Up, "scroll up", PAGES),
    quiet("up", Press::Up, Key::Up, "scroll up", PAGES),
    bind("j", Press::Typed('j'), Key::Down, "scroll down", PAGES),
    quiet("down", Press::Down, Key::Down, "scroll down", PAGES),
    quiet("k", Press::Typed('k'), Key::Up, "up", LISTS),
    quiet("up", Press::Up, Key::Up, "up", LISTS),
    quiet("j", Press::Typed('j'), Key::Down, "down", LISTS),
    quiet("down", Press::Down, Key::Down, "down", LISTS),
    quiet("g", Press::Typed('g'), Key::Top, "first", EVERY),
    quiet("home", Press::Home, Key::Top, "first", EVERY),
    quiet("G", Press::Typed('G'), Key::Bottom, "last", EVERY),
    quiet("end", Press::End, Key::Bottom, "last", EVERY),
    quiet("pgup", Press::PageUp, Key::PageUp, "a screen up", EVERY),
    quiet(
        "pgdn",
        Press::PageDown,
        Key::PageDown,
        "a screen down",
        EVERY,
    ),
    bind("enter", Press::Enter, Key::Enter, "join, or start", BOXES),
    bind("n", Press::Typed('n'), Key::New, "new", BOXES),
    bind("s", Press::Typed('s'), Key::Ssh, "ssh", BOXES),
    bind("d", Press::Typed('d'), Key::Stop, "stop", BOXES),
    bind("N", Press::Typed('N'), Key::Rename, "rename", BOXES),
    bind("r", Press::Typed('r'), Key::Reset, "reset", BOXES),
    bind("x", Press::Typed('x'), Key::Remove, "remove", BOXES),
    bind("enter", Press::Enter, Key::Enter, "recipe", ROLES),
    bind("a", Press::Typed('a'), Key::Add, "install", ROLES),
    bind("x", Press::Typed('x'), Key::Remove, "uninstall", ROLES),
    bind(
        "x",
        Press::Typed('x'),
        Key::Remove,
        "give back the dead",
        STORE,
    ),
    bind(
        "u",
        Press::Typed('u'),
        Key::Widen,
        "also unreferenced",
        STORE,
    ),
    bind("s", Press::Typed('s'), Key::Add, "keep one", SECRETS),
    bind("x", Press::Typed('x'), Key::Remove, "forget", SECRETS),
    bind("t", Press::Typed('t'), Key::Trust, "trust", SSH),
    bind("d", Press::Typed('d'), Key::Toggle, "default", SSH),
    bind("a", Press::Typed('a'), Key::Add, "add host", SSH),
    bind("x", Press::Typed('x'), Key::Remove, "remove", SSH),
    bind("r", Press::Typed('r'), Key::Reset, "reload", SSH),
    bind("r", Press::Typed('r'), Key::Reset, "probe again", DOCTOR),
    bind("tab", Press::Tab, Key::NextTab, "next tab", TABS),
    bind("/", Press::Typed('/'), Key::Filter, "filter", TABS),
    bind(":", Press::Typed(':'), Key::Palette, "commands", TABS),
    bind("q", Press::Typed('q'), Key::Quit, "quit", TABS),
    quiet("esc", Press::Escape, Key::Cancel, "clear or quit", TABS),
    bind("space", Press::Typed(' '), Key::Toggle, "toggle", CHECK),
    bind("enter", Press::Enter, Key::Enter, "apply", CHECK),
    bind("q", Press::Typed('q'), Key::Quit, "back", CHECK),
    quiet("esc", Press::Escape, Key::Cancel, "back", CHECK),
    bind("enter", Press::Enter, Key::Enter, "choose", PICK),
    bind("/", Press::Typed('/'), Key::Filter, "filter", PICK),
    bind("q", Press::Typed('q'), Key::Quit, "back", PICK),
    quiet("esc", Press::Escape, Key::Cancel, "clear or back", PICK),
    bind(
        "enter",
        Press::Enter,
        Key::Enter,
        "set, or start on the last line",
        FORM,
    ),
    bind("q", Press::Typed('q'), Key::Quit, "back", FORM),
    quiet("esc", Press::Escape, Key::Cancel, "back", FORM),
    bind("enter", Press::Enter, Key::Enter, "give it", ASK),
    bind("esc", Press::Escape, Key::Cancel, "back", ASK),
    bind("enter", Press::Enter, Key::Enter, "start", CONFIRM),
    bind("q", Press::Typed('q'), Key::Quit, "back", PAGES),
    quiet("esc", Press::Escape, Key::Quit, "back", PAGES),
    // Named on the question it answers, not on the hint line.
    quiet("y", Press::Typed('y'), Key::Yes, "confirm", TABS),
    bind("?", Press::Typed('?'), Key::Help, "keys", EVERY),
];

/// Which command this press is on this screen, if it is one.
fn command(press: Press, on: u16) -> Option<Key> {
    BINDINGS
        .iter()
        .find(|binding| binding.press == press && binding.on & on != 0)
        .map(|binding| binding.key)
}

/// The keycap a screen names a key by.
fn cap_for(key: Key, on: u16) -> &'static str {
    BINDINGS
        .iter()
        .find(|binding| binding.key == key && binding.on & on != 0)
        .map_or("?", |binding| binding.cap)
}

fn hints_for(on: u16) -> Vec<Hint> {
    BINDINGS
        .iter()
        .filter(|binding| binding.hinted && binding.on & on != 0)
        .map(|binding| Hint {
            cap: binding.cap,
            does: binding.does,
        })
        .collect()
}

/// What `?` shows: every key of this screen, the quiet ones included.
fn keys_page(on: u16) -> String {
    let mut said = String::from("keys on this screen\n\n");
    let mut rows: Vec<Vec<String>> = Vec::new();
    for binding in BINDINGS.iter().filter(|binding| binding.on & on != 0) {
        // A key spelled two ways, `k` and up, is one row with both caps.
        match rows
            .iter_mut()
            .find(|row| row.get(1).is_some_and(|does| does == binding.does))
        {
            Some(row) => row[0] = format!("{}  {}", row[0], binding.cap),
            None => rows.push(vec![binding.cap.to_owned(), binding.does.to_owned()]),
        }
    }
    said.push_str(&crate::table::render(&rows));
    said.push_str("\nEvery screen has its own keys; this is the one you are on.\n");
    said
}

/// What the panel is looking at: the tool's own nouns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tab {
    #[default]
    Boxes,
    Roles,
    Store,
    Secrets,
    Ssh,
    Doctor,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Boxes,
        Tab::Roles,
        Tab::Store,
        Tab::Secrets,
        Tab::Ssh,
        Tab::Doctor,
    ];

    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Tab::Boxes => "boxes",
            Tab::Roles => "roles",
            Tab::Store => "store",
            Tab::Secrets => "secrets",
            Tab::Ssh => "ssh",
            Tab::Doctor => "host",
        }
    }

    /// Which bindings this tab answers to.
    fn keys(self) -> u16 {
        match self {
            Tab::Boxes => on::BOXES,
            Tab::Roles => on::ROLES,
            Tab::Store => on::STORE,
            Tab::Secrets => on::SECRETS,
            Tab::Ssh => on::SSH,
            Tab::Doctor => on::DOCTOR,
        }
    }

    fn next(self) -> Tab {
        Tab::ALL[(self as usize + 1) % Tab::ALL.len()]
    }
}

/// One row of a tab that is not the box list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetRow {
    /// What an act on this row names it by: a role's name, a secret's
    /// name, a path in the store.
    pub key: String,
    pub cells: Vec<String>,
    pub tone: Tone,
    pub detail: Vec<Detail>,
}

/// A tab's rows, gathered by the binary because reading roles, walking
/// the store and probing the host are I/O.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    pub columns: Vec<Column>,
    pub rows: Vec<SheetRow>,
    /// What to say when there are no rows.
    pub empty: String,
    pub summary: Option<String>,
}

/// The cursor on one list and the filter that narrows it.
///
/// The cursor names its row by key, not by place: rows come, go and
/// re-sort under it, and a key pressed after that must still act on the
/// row it was on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct List<K> {
    on: Option<K>,
    filter: String,
}

impl<K> Default for List<K> {
    fn default() -> Self {
        List {
            on: None,
            filter: String::new(),
        }
    }
}

impl<K: Clone + PartialEq> List<K> {
    /// Whether a row that can be found by `about` is one the filter
    /// leaves. A substring, whatever its case: a filter finds a row
    /// already known to be there.
    fn shows(&self, about: &[String]) -> bool {
        let wanted = self.filter.to_lowercase();
        self.filter.is_empty() || about.iter().any(|one| one.to_lowercase().contains(&wanted))
    }

    /// Where the cursor is among the rows the filter leaves.
    fn at(&self, keys: &[K]) -> Option<usize> {
        let on = self.on.as_ref()?;
        keys.iter().position(|key| key == on)
    }

    /// Puts a cursor whose row is gone on the row now at `place`.
    fn anchor(&mut self, keys: &[K], place: usize) {
        if self.at(keys).is_none() {
            self.on = keys.get(place.min(keys.len().saturating_sub(1))).cloned();
        }
    }

    /// One press while the filter is being typed, and whether the typing
    /// goes on. `enter` keeps what is typed, `esc` takes all of it back.
    fn typed(&mut self, press: Press) -> bool {
        match press {
            Press::Enter => return false,
            Press::Escape => {
                self.filter.clear();
                return false;
            }
            Press::Backspace => {
                self.filter.pop();
            }
            Press::Typed(c) => self.filter.push(c),
            Press::Tab
            | Press::Up
            | Press::Down
            | Press::Home
            | Press::End
            | Press::PageUp
            | Press::PageDown => {}
        }
        true
    }

    /// What is left of `key` for the screen once the list has done what
    /// is its own: moved the cursor, or taken a filter back.
    fn took(&mut self, key: Key, keys: &[K], page: usize) -> Option<Key> {
        match key {
            Key::Up | Key::Down | Key::Top | Key::Bottom | Key::PageUp | Key::PageDown => {
                let last = keys.len().saturating_sub(1);
                let at = step(self.at(keys).unwrap_or(0), last, page, key);
                self.on = keys.get(at).cloned();
                None
            }
            Key::Cancel if !self.filter.is_empty() => {
                self.filter.clear();
                None
            }
            other => Some(other),
        }
    }

    /// What a heading says about the filter: rows missing for a reason
    /// nobody can see would read as rows that are not there.
    fn narrowed(&self, typing: bool, shown: usize, of: usize) -> String {
        if typing {
            format!("   /{}_", self.filter)
        } else if self.filter.is_empty() {
            String::new()
        } else {
            format!(
                "   /{}   {shown} of {of}   {} clears",
                self.filter,
                cap_for(Key::Cancel, on::PICK)
            )
        }
    }
}

/// Where a movement key takes a cursor at `at` in `0..=last`. One body,
/// so a list and a text move the same way.
fn step(at: usize, last: usize, page: usize, key: Key) -> usize {
    let page = page.max(1);
    match key {
        Key::Up => at.saturating_sub(1),
        Key::Down => at.saturating_add(1).min(last),
        Key::Top => 0,
        Key::Bottom => last,
        Key::PageUp => at.saturating_sub(page),
        Key::PageDown => at.saturating_add(page).min(last),
        _ => at.min(last),
    }
}

/// The keys the screens understand, decoded from a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    Top,
    Bottom,
    PageUp,
    PageDown,
    Enter,
    Stop,
    New,
    /// Install a role, or keep a secret: what this tab adds.
    Add,
    Remove,
    /// Reset a box, or run the probes again: what this tab starts over.
    Reset,
    Rename,
    /// Open per-box SSH host checklist.
    Ssh,
    /// Verify and trust an SSH host's fingerprint.
    Trust,
    /// Toggle a default or checklist item.
    Toggle,
    /// Widen what the store would give back to what nothing references.
    Widen,
    Filter,
    Palette,
    NextTab,
    Help,
    /// Take back what is up, or leave when nothing is.
    Cancel,
    /// The one key that answers a question.
    Yes,
    Quit,
}

/// Something the panel does without leaving the screen. The outcome comes
/// back through [`Panel::acted`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Kill this box's PID 1; its own `wormhole box` cleans up.
    Stop(u32),
    Remove(String),
    /// Take this role's name back. What it points at is left alone.
    Uninstall(String),
    /// Keep a value the recipes ask for, for every box.
    Keep(String, String),
    Forget(String),
    /// Give back what the store can prove is finished with and, widened,
    /// what no box here references either.
    Sweep(bool),
    /// Empty this box's home, keeping the box itself.
    Reset(String),
    Rename(String, String),
    /// Toggle whether an SSH host is granted by default to boxes.
    ToggleSshDefault(String),
    /// Remove a custom SSH host (and clear its default flag).
    RemoveSsh(String),
    /// Set a box's explicit SSH host list (live-applied if running).
    SetBoxSsh(String, Vec<String>),
}

impl Act {
    /// What has to be answered before this is done, or `None` when it can
    /// be undone by doing it again: a stopped box starts, a name changes.
    fn question(&self) -> Option<String> {
        match self {
            Act::Stop(_)
            | Act::Rename(..)
            | Act::Keep(..)
            | Act::ToggleSshDefault(_)
            | Act::SetBoxSsh(..) => None,
            Act::RemoveSsh(name) => Some(format!("remove custom SSH host {name}?")),
            Act::Remove(id) => Some(format!(
                "remove box {id}? its home goes with it — history, logins, \
                 and whatever the agent installed."
            )),
            Act::Uninstall(name) => Some(format!(
                "uninstall role {name}? the name goes; the directory or the \
                 commit it points at is left alone."
            )),
            Act::Forget(name) => Some(format!(
                "forget {name}? the next box whose recipe asks for it asks you again."
            )),
            Act::Sweep(widened) => Some(format!(
                "give back everything the store can prove is finished with{}?",
                if *widened {
                    ", and everything no box here references"
                } else {
                    ""
                }
            )),
            Act::Reset(id) => Some(format!(
                "reset box {id}? it keeps its id, name and workspace, and starts \
                 next time with an empty home."
            )),
        }
    }

    /// What the screen says once it has happened, and what the command
    /// that does the same work prints.
    #[must_use]
    pub fn done(&self) -> String {
        match self {
            Act::Stop(_) => "stopping that box".to_owned(),
            Act::Remove(id) => format!("box {id} removed"),
            Act::Reset(id) => format!("box {id} reset; its next start begins fresh"),
            Act::Rename(id, name) => format!("box {id} is now {name}"),
            Act::Uninstall(name) => format!("role {name} uninstalled"),
            Act::Keep(name, _) => format!("{name} kept for every box"),
            Act::Forget(name) => format!("{name} forgotten"),
            Act::Sweep(_) => "the store gave back what it could prove".to_owned(),
            Act::ToggleSshDefault(name) => format!("updated default SSH host {name}"),
            Act::RemoveSsh(name) => format!("removed SSH host {name}"),
            Act::SetBoxSsh(id, hosts) if hosts.is_empty() => {
                format!("box {id}: SSH access cleared")
            }
            Act::SetBoxSsh(id, hosts) => {
                format!("box {id}: SSH hosts set to {}", hosts.join(", "))
            }
        }
    }
}

/// What the binary must do after a key on the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Redraw,
    /// Leave the panel and join this running box.
    Attach(String),
    /// Leave the panel and ask which workspace to start this idle box in.
    Workspaces(String),
    /// Leave the panel and start another box in the current workspace.
    New,
    /// Put this text on a screen of its own.
    Read(String),
    /// Go to this tab.
    Goto(Tab),
    /// Leave the panel and run this command of the tool's own on the
    /// terminal, as the palette shows it.
    Run(Vec<String>),
    /// Every command this tool has, as a list to pick from.
    Commands(Vec<Entry>),
    /// Read this tab's rows again and hand them back.
    Gather(Tab),
    /// Show this role's whole recipe.
    Show(String),
    /// Ask which role to install, then install it.
    Install,
    /// Ask for a secret to keep.
    Keep,
    /// Ask for a name for this box, then set it.
    Name(String),
    /// Open per-box SSH host checklist for this box id.
    BoxSsh(String),
    /// Scan and interactively trust this SSH host's fingerprint.
    TrustSsh(String),
    /// Ask for a custom SSH host (`[user@]host[:port]`) to add.
    AddSsh,
    Quit,
    /// Do this, then report through [`Panel::acted`]. Made only by
    /// [`Panel::put`], once any question the act carries is answered.
    Do(Act),
    /// An act not yet asked about: it goes through [`Panel::put`].
    Ask(Act),
}

/// Who the keyboard belongs to on the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    /// Keys are commands. With what the last one came to, when that has
    /// to be said: a key that could not act must not look like a key the
    /// panel does not know.
    Keys(Option<Note>),
    /// Letters go into the filter.
    Filter,
    /// A question is up, and this is its act and its words.
    Question(Act, String),
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Keys(None)
    }
}

/// How each column of the box table gives way, in the order of
/// [`home::list_header`]. The name goes first: several boxes share one,
/// and the lines under the list show it anyway.
const BOX_FITS: [Fit; 8] = [
    Fit::Fixed,
    Fit::Drop(0),
    Fit::Drop(4),
    Fit::Fixed,
    Fit::Drop(1),
    Fit::Drop(2),
    Fit::Drop(3),
    Fit::Flex(Keeps::End),
];

/// The panel: every box this host keeps, running or idle, and a tab for
/// each of the tool's other nouns.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Panel {
    boxes: Vec<Listing>,
    /// What the last scan could not read.
    problems: Vec<String>,
    tab: Tab,
    /// The rows of every tab but the box list, as last gathered.
    sheets: BTreeMap<Tab, Sheet>,
    /// One cursor and filter a tab, so coming back to a tab comes back to
    /// the row it was left on.
    lists: [List<String>; Tab::ALL.len()],
    mode: Mode,
    /// Whether the store tab counts what no box on this host references.
    widened: bool,
    /// Tabs whose rows are being gathered in the background.
    loading: BTreeSet<Tab>,
}

/// Everything a box can be found by. Read off the record, not the drawn
/// row: that carries an age, which changes every minute.
fn about(entry: &Listing) -> Vec<String> {
    let record = &entry.record;
    let state = if entry.running.is_some() {
        "running"
    } else {
        "idle"
    };
    [Some(record.id.as_str()), Some(state)]
        .into_iter()
        .chain([
            record.alias.as_deref(),
            record.name.as_deref(),
            record.role.as_deref(),
            record.agent.as_deref(),
        ])
        .flatten()
        .map(str::to_owned)
        .chain(
            record
                .workspaces()
                .map(|workspace| workspace.display().to_string()),
        )
        .collect()
}

/// What the table has no column for: the workspaces most of all.
fn box_detail(entry: &Listing, exists: &dyn Fn(&Path) -> bool) -> Vec<Detail> {
    let record = &entry.record;
    let mut detail = vec![
        Detail::or_dash("alias", record.alias.as_deref()),
        match entry.running {
            Some(pid) => Detail::said("state", format!("running (pid {pid})")).toned(Tone::Good),
            None => Detail::said("state", "idle").toned(Tone::Dim),
        },
        Detail::or_dash("product", record.agent.as_deref()),
        match record.source.as_deref() {
            Some(source) => Detail::said("role", source),
            None => Detail::said("role", "this workspace's wormhole.toml").toned(Tone::Dim),
        },
        match record.ssh_hosts.as_deref() {
            Some([]) => Detail::said("ssh", "none").toned(Tone::Dim),
            Some(hosts) => Detail::said("ssh", hosts.join(", ")),
            None => Detail::said("ssh", "defaults").toned(Tone::Dim),
        },
        Detail::said("workspaces", ""),
    ];
    for one in home::served(record, exists) {
        let mark = one.mark();
        let path = one.path.display();
        detail.push(
            Detail::path(
                "",
                if mark.is_empty() {
                    path.to_string()
                } else {
                    format!("{path}  {mark}")
                },
            )
            .toned(if one.gone { Tone::Bad } else { Tone::Plain }),
        );
    }
    detail
}

impl Panel {
    fn list(&self) -> &List<String> {
        &self.lists[self.tab as usize]
    }

    fn list_mut(&mut self) -> &mut List<String> {
        &mut self.lists[self.tab as usize]
    }

    /// The boxes the filter leaves.
    fn shown_boxes(&self) -> impl Iterator<Item = &Listing> {
        let list = &self.lists[Tab::Boxes as usize];
        self.boxes
            .iter()
            .filter(move |entry| list.filter.is_empty() || list.shows(&about(entry)))
    }

    /// The rows of the tab that is up, when it is not the box list.
    fn sheet_rows(&self) -> impl Iterator<Item = &SheetRow> {
        self.sheets
            .get(&self.tab)
            .into_iter()
            .flat_map(|sheet| &sheet.rows)
            .filter(|row| self.list().shows(&row.cells))
    }

    /// What the rows of the tab that is up are keyed by, filtered.
    fn keys(&self) -> Vec<String> {
        match self.tab {
            Tab::Boxes => self
                .shown_boxes()
                .map(|entry| entry.record.id.clone())
                .collect(),
            Tab::Roles | Tab::Store | Tab::Secrets | Tab::Ssh | Tab::Doctor => {
                self.sheet_rows().map(|row| row.key.clone()).collect()
            }
        }
    }

    /// How many rows the tab that is up holds before the filter.
    fn all(&self) -> usize {
        match self.tab {
            Tab::Boxes => self.boxes.len(),
            Tab::Roles | Tab::Store | Tab::Secrets | Tab::Ssh | Tab::Doctor => self
                .sheets
                .get(&self.tab)
                .map_or(0, |sheet| sheet.rows.len()),
        }
    }

    /// Where the cursor is among the rows shown. Derived, never stored.
    fn row(&self) -> Option<usize> {
        self.list().at(&self.keys())
    }

    /// Puts a cursor whose row is gone on the row now at `place`.
    fn anchor(&mut self, place: usize) {
        let keys = self.keys();
        self.list_mut().anchor(&keys, place);
    }

    /// The box the cursor is on. Only the box list has one.
    fn here(&self) -> Option<&Listing> {
        if self.tab != Tab::Boxes {
            return None;
        }
        let on = self.list().on.as_ref()?;
        self.shown_boxes().find(|entry| entry.record.id == *on)
    }

    /// The key of the row the cursor is on.
    fn key(&self) -> Option<&str> {
        self.row()?;
        self.list().on.as_deref()
    }

    /// Swaps in a fresh scan. The cursor stays on its box, and when that
    /// box is gone, on the row that took its place.
    pub fn refresh(&mut self, scan: Scan) {
        let was = self.row();
        self.boxes = scan.boxes;
        self.problems = scan.problems;
        if self.tab == Tab::Boxes {
            self.anchor(was.unwrap_or(0));
        }
    }

    /// Hands a tab the rows the binary gathered for it.
    pub fn show(&mut self, tab: Tab, sheet: Sheet) {
        self.loading.remove(&tab);
        let was = self.row();
        self.sheets.insert(tab, sheet);
        if tab == self.tab {
            self.anchor(was.unwrap_or(0));
        }
    }

    /// Marks a tab as gathering in the background, so its screen says so.
    pub fn loading(&mut self, tab: Tab) {
        self.loading.insert(tab);
    }

    /// Stops waiting for a tab whose gather ended without a sheet.
    pub fn stop_loading(&mut self, tab: Tab) {
        self.loading.remove(&tab);
    }

    /// Whether the store tab should count what nothing references, for
    /// the caller that gathers those rows.
    #[must_use]
    pub fn widened(&self) -> bool {
        self.widened
    }

    #[must_use]
    pub fn tab(&self) -> Tab {
        self.tab
    }

    fn refuse(&mut self, why: &str) -> Action {
        self.mode = Mode::Keys(Some(Note {
            text: why.to_owned(),
            level: Level::Refusal,
        }));
        Action::Redraw
    }

    pub fn update(&mut self, press: Press, seen: Seen) -> Action {
        // Taken, so what the last key came to never outlives the next
        // key, and no key can leave a question standing.
        match std::mem::take(&mut self.mode) {
            Mode::Filter => {
                if self.list_mut().typed(press) {
                    self.mode = Mode::Filter;
                }
                self.anchor(0);
                Action::Redraw
            }
            Mode::Question(act, _) => match command(press, on::TABS) {
                Some(Key::Yes) => Action::Do(act),
                _ => self.refuse("cancelled; nothing was touched"),
            },
            Mode::Keys(_) => match command(press, self.tab.keys()) {
                Some(key) => self.pressed(key, seen),
                None => Action::Redraw,
            },
        }
    }

    fn pressed(&mut self, key: Key, seen: Seen) -> Action {
        let keys = self.keys();
        let Some(key) = self.list_mut().took(key, &keys, seen.page) else {
            self.anchor(0);
            return Action::Redraw;
        };
        match key {
            Key::Quit | Key::Cancel => Action::Quit,
            Key::Filter => {
                self.mode = Mode::Filter;
                Action::Redraw
            }
            Key::NextTab => self.goto(self.tab.next()),
            Key::Help => Action::Read(keys_page(self.tab.keys())),
            Key::Palette => Action::Commands(self.commands()),
            key if self.tab == Tab::Boxes => self.on_box(key),
            key => self.on_sheet(key),
        }
    }

    /// What a key does to the box the cursor is on.
    fn on_box(&mut self, key: Key) -> Action {
        if key == Key::New {
            return Action::New;
        }
        let Some(entry) = self.here() else {
            return Action::Redraw;
        };
        let id = entry.record.id.clone();
        match (key, entry.running) {
            (Key::Enter, Some(_)) => Action::Attach(id),
            (Key::Enter, None) => Action::Workspaces(id),
            (Key::Stop, Some(pid)) => Action::Do(Act::Stop(pid)),
            (Key::Stop, None) => self.refuse(&format!(
                "that box is not running; {} starts it again",
                cap_for(Key::Enter, on::BOXES)
            )),
            (Key::Rename, Some(_)) => self
                .refuse("that box is running; a name it started under cannot be changed under it"),
            (Key::Rename, None) => Action::Name(id),
            // Both touch the home a running agent is writing to.
            (Key::Remove | Key::Reset, Some(_)) => self.refuse(&format!(
                "that box is running; {} stops it first",
                cap_for(Key::Stop, on::BOXES)
            )),
            (Key::Remove, None) => self.put(Act::Remove(id)),
            (Key::Reset, None) => self.put(Act::Reset(id)),
            (Key::Ssh, _) => Action::BoxSsh(id),
            _ => Action::Redraw,
        }
    }

    /// What a key does on a tab that is not the box list.
    fn on_sheet(&mut self, key: Key) -> Action {
        let row = self.key().map(str::to_owned);
        match (self.tab, key, row) {
            (Tab::Doctor, Key::Reset, _) => Action::Gather(Tab::Doctor),
            (Tab::Store, Key::Widen, _) => {
                self.widened = !self.widened;
                Action::Gather(Tab::Store)
            }
            // What `x` gives back is what the sweep has proven, not a row.
            (Tab::Store, Key::Remove, _) => self.put(Act::Sweep(self.widened)),
            (Tab::Roles, Key::Add, _) => Action::Install,
            (Tab::Roles, Key::Enter, Some(name)) => Action::Show(name),
            (Tab::Roles, Key::Remove, Some(name)) => self.put(Act::Uninstall(name)),
            (Tab::Secrets, Key::Add, _) => Action::Keep,
            (Tab::Secrets, Key::Remove, Some(name)) => self.put(Act::Forget(name)),
            (Tab::Ssh, Key::Trust, Some(name)) => Action::TrustSsh(name),
            (Tab::Ssh, Key::Toggle, Some(name)) => self.put(Act::ToggleSshDefault(name)),
            (Tab::Ssh, Key::Add, _) => Action::AddSsh,
            (Tab::Ssh, Key::Remove, Some(name)) => self.put(Act::RemoveSsh(name)),
            (Tab::Ssh, Key::Reset, _) => Action::Gather(Tab::Ssh),
            _ => Action::Redraw,
        }
    }

    /// Puts an act's question up, or does it when it asks nothing.
    pub fn put(&mut self, act: Act) -> Action {
        match act.question() {
            None => Action::Do(act),
            Some(question) => {
                let answers = format!(
                    "{question} {} confirm, any other key cancel",
                    cap_for(Key::Yes, on::TABS)
                );
                self.mode = Mode::Question(act, answers);
                Action::Redraw
            }
        }
    }

    /// What an act the panel asked for came to.
    pub fn acted(&mut self, act: &Act, outcome: Result<(), String>) {
        self.mode = Mode::Keys(Some(match outcome {
            Ok(()) => Note {
                text: act.done(),
                level: Level::Info,
            },
            Err(why) => Note {
                text: why,
                level: Level::Refusal,
            },
        }));
    }

    /// Moves to a tab and asks for its rows. The filter stays behind: it
    /// was typed over the list being left.
    pub fn goto(&mut self, tab: Tab) -> Action {
        self.list_mut().filter.clear();
        self.tab = tab;
        self.mode = Mode::default();
        self.anchor(0);
        Action::Gather(tab)
    }

    fn note(&self) -> Option<Note> {
        match &self.mode {
            Mode::Keys(note) => note.clone(),
            Mode::Filter => None,
            Mode::Question(_, text) => Some(Note {
                text: text.clone(),
                level: Level::Question,
            }),
        }
    }

    /// What the scan could not read, capped, with the rest counted.
    fn notices(&self) -> Vec<String> {
        if self.problems.is_empty() {
            return Vec::new();
        }
        let mut said = vec!["could not read:".to_owned()];
        said.extend(
            self.problems
                .iter()
                .take(PROBLEMS_SHOWN)
                .map(|problem| format!("  {problem}")),
        );
        let hidden = self.problems.len().saturating_sub(PROBLEMS_SHOWN);
        if hidden > 0 {
            said.push(format!("  ... and {hidden} more"));
        }
        said
    }

    /// The tabs, the one that is up marked, and what the list is
    /// narrowed to.
    fn heading(&self) -> String {
        let mut bar: String = Tab::ALL
            .iter()
            .map(|tab| {
                if *tab == self.tab {
                    format!("[{}]", tab.title())
                } else {
                    format!(" {} ", tab.title())
                }
            })
            .collect();
        let typing = self.mode == Mode::Filter;
        bar.push_str(&self.list().narrowed(typing, self.keys().len(), self.all()));
        bar
    }

    /// What the panel shows. `exists` says whether a workspace is still
    /// there, which this crate may not look up.
    #[must_use]
    pub fn view(&self, now_unix: u64, exists: &dyn Fn(&Path) -> bool) -> ListView {
        let filter = &self.list().filter;
        let table = match self.tab {
            Tab::Boxes => ListView {
                columns: home::list_header()
                    .iter()
                    .zip(BOX_FITS)
                    .map(|(title, fit)| Column::new(title, fit))
                    .collect(),
                rows: self
                    .shown_boxes()
                    .map(|entry| Row {
                        cells: home::list_row(entry, now_unix),
                        tone: if entry.running.is_some() {
                            Tone::Good
                        } else {
                            Tone::Plain
                        },
                    })
                    .collect(),
                empty: if self.boxes.is_empty() {
                    home::NO_BOXES_YET.to_owned()
                } else {
                    format!("no box matches {filter}")
                },
                detail: self
                    .here()
                    .map(|entry| box_detail(entry, exists))
                    .unwrap_or_default(),
                ..ListView::default()
            },
            Tab::Roles | Tab::Store | Tab::Secrets | Tab::Ssh | Tab::Doctor => {
                let sheet = self.sheets.get(&self.tab);
                let on = self.key();
                let loading = self.loading.contains(&self.tab);
                let mut list = ListView {
                    columns: sheet.map(|sheet| sheet.columns.clone()).unwrap_or_default(),
                    rows: self
                        .sheet_rows()
                        .map(|row| Row {
                            cells: row.cells.clone(),
                            tone: row.tone,
                        })
                        .collect(),
                    empty: match sheet {
                        Some(sheet) if !sheet.rows.is_empty() => {
                            format!("nothing matches {filter}")
                        }
                        Some(sheet) => sheet.empty.clone(),
                        None => String::new(),
                    },
                    summary: sheet.and_then(|sheet| sheet.summary.clone()),
                    detail: self
                        .sheet_rows()
                        .find(|row| Some(row.key.as_str()) == on)
                        .map(|row| row.detail.clone())
                        .unwrap_or_default(),
                    ..ListView::default()
                };
                if loading {
                    if list.rows.is_empty() {
                        list.empty = "loading…".to_owned();
                    }
                    if list.note.is_none() {
                        list.note = Some(Note {
                            text: "loading…".to_owned(),
                            level: Level::Busy,
                        });
                    }
                }
                list
            }
        };
        ListView {
            heading: self.heading(),
            selected: self.row(),
            notices: self.notices(),
            note: self.note().or(table.note.clone()),
            hints: hints_for(self.tab.keys()),
            ..table
        }
    }
}

/// What the list of a new box's recipes is choosing.
pub const NEW_HEADING: &str = "start a new box from:";

/// What the product list is choosing. One string, so the panel's `n` and
/// `wormhole box` cannot ask the same question in two wordings.
pub const RUN_HEADING: &str = "run as:";

/// What the workspace list is choosing.
pub const WHERE_HEADING: &str = "start this box in:";

/// What the command palette is choosing.
pub const COMMANDS_HEADING: &str = "every command, on what the cursor is on:";

/// A list to pick one thing from: a recipe, a product, a workspace, a
/// command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    heading: &'static str,
    /// The cells of each item, in the order they were handed over.
    items: Vec<Vec<String>>,
    /// Keyed by the item's place in `items`, which is what is picked.
    list: List<usize>,
    typing: bool,
}

impl Picker {
    #[must_use]
    pub fn new(heading: &'static str, items: Vec<String>) -> Picker {
        Picker::of(heading, items.into_iter().map(|item| vec![item]).collect())
    }

    /// The palette: what each command does beside the line it is.
    #[must_use]
    pub fn commands(entries: &[Entry]) -> Picker {
        Picker::of(
            COMMANDS_HEADING,
            entries
                .iter()
                .map(|entry| vec![entry.does.clone(), entry.command.clone()])
                .collect(),
        )
    }

    fn of(heading: &'static str, items: Vec<Vec<String>>) -> Picker {
        Picker {
            heading,
            list: List {
                on: (!items.is_empty()).then_some(0),
                filter: String::new(),
            },
            items,
            typing: false,
        }
    }

    /// The same list with the cursor already on one item.
    #[must_use]
    pub fn starting_at(mut self, at: usize) -> Picker {
        self.list.on = None;
        self.list.anchor(&self.keys(), at);
        self
    }

    /// The items the filter leaves.
    fn keys(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|at| self.list.shows(&self.items[*at]))
            .collect()
    }

    fn anchor(&mut self) {
        let keys = self.keys();
        self.list.anchor(&keys, 0);
    }
}

impl Screen for Picker {
    /// The place of the item picked in the list handed over, or nothing
    /// when the list was backed out of.
    type Done = Option<usize>;

    fn view(&self) -> View<'_> {
        let keys = self.keys();
        let width = self.items.first().map_or(1, Vec::len);
        View::List(ListView {
            heading: format!(
                "{}{}",
                self.heading,
                self.list
                    .narrowed(self.typing, keys.len(), self.items.len())
            ),
            columns: (1..=width)
                .map(|at| {
                    let fit = if at == width {
                        Fit::Flex(Keeps::Start)
                    } else {
                        Fit::Fixed
                    };
                    Column::new("", fit)
                })
                .collect(),
            rows: keys
                .iter()
                .map(|at| Row {
                    cells: self.items[*at].clone(),
                    tone: Tone::Plain,
                })
                .collect(),
            selected: self.list.at(&keys),
            empty: if self.items.is_empty() {
                "nothing to pick".to_owned()
            } else {
                format!("nothing matches {}", self.list.filter)
            },
            hints: hints_for(on::PICK),
            ..ListView::default()
        })
    }

    fn update(&mut self, press: Press, seen: Seen) -> Step<Option<usize>> {
        if self.typing {
            self.typing = self.list.typed(press);
            self.anchor();
            return Step::Stay;
        }
        let Some(key) = command(press, on::PICK) else {
            return Step::Stay;
        };
        let keys = self.keys();
        let Some(key) = self.list.took(key, &keys, seen.page) else {
            self.anchor();
            return Step::Stay;
        };
        match key {
            Key::Enter => match self.list.at(&keys) {
                Some(at) => Step::Done(Some(keys[at])),
                None => Step::Stay,
            },
            Key::Quit | Key::Cancel => Step::Done(None),
            Key::Filter => {
                self.typing = true;
                Step::Stay
            }
            Key::Help => Step::Read(keys_page(on::PICK)),
            _ => Step::Stay,
        }
    }
}

/// One installed role, as the binary read it off the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleRow {
    pub name: String,
    /// The directory it points at, or the pinned repository.
    pub from: String,
    /// Whether it can start, in the words `role list` uses.
    pub state: String,
}

impl RoleRow {
    /// The columns [`RoleRow::cells`] fills.
    pub const COLUMNS: [&'static str; 3] = ["NAME", "FROM", "STATE"];

    /// One row of a listing of the installed roles.
    #[must_use]
    pub fn cells(&self) -> Vec<String> {
        vec![self.name.clone(), self.from.clone(), self.state.clone()]
    }

    fn ready(&self) -> bool {
        self.state == crate::source::Missing::Nothing.state()
    }
}

/// `titles` as the columns of a tab, each giving way as `fits` says.
fn columns<const N: usize>(titles: [&str; N], fits: [Fit; N]) -> Vec<Column> {
    titles
        .into_iter()
        .zip(fits)
        .map(|(title, fit)| Column::new(title, fit))
        .collect()
}

/// The roles tab: what is installed, and whether each can start.
#[must_use]
pub fn roles_sheet(roles: &[RoleRow], at: &str) -> Sheet {
    Sheet {
        columns: columns(
            RoleRow::COLUMNS,
            [Fit::Fixed, Fit::Flex(Keeps::End), Fit::Fixed],
        ),
        rows: roles
            .iter()
            .map(|role| SheetRow {
                key: role.name.clone(),
                cells: role.cells(),
                tone: if role.ready() { Tone::Plain } else { Tone::Bad },
                detail: vec![
                    Detail::said("name", role.name.as_str()),
                    Detail::path("from", role.from.as_str()),
                    Detail::said("state", role.state.as_str()),
                ],
            })
            .collect(),
        empty: format!("no roles installed in {at}"),
        summary: None,
    }
}

/// The store tab: the rows and the total `wormhole gc` reports.
#[must_use]
pub fn store_sheet(store: &crate::gc::Store, sweep: crate::gc::Sweep) -> Sheet {
    let plan = crate::gc::plan(store, sweep);
    let mut summary = crate::gc::totals(&plan);
    if plan.offered > 0 {
        summary.push_str(&format!(
            "   {} takes {} more that no box here references",
            cap_for(Key::Widen, on::STORE),
            crate::gc::Bytes(plan.offered)
        ));
    }
    Sheet {
        columns: columns(
            crate::gc::COLUMNS,
            [Fit::Fixed, Fit::Fixed, Fit::Flex(Keeps::End)],
        ),
        rows: store
            .items
            .iter()
            .map(|item| SheetRow {
                key: item.path.display().to_string(),
                cells: item.cells(),
                tone: if item.verdict.taken_by(sweep) {
                    Tone::Bad
                } else {
                    Tone::Dim
                },
                detail: vec![
                    Detail::path("path", item.path.display().to_string()),
                    Detail::said("size", crate::gc::Bytes(item.bytes).to_string()),
                    Detail::said("what", item.verdict.word()),
                    Detail::said("why", item.verdict.reason()),
                ],
            })
            .collect(),
        empty: crate::gc::EMPTY.to_owned(),
        summary: Some(summary),
    }
}

/// The secrets tab. Names only: a value on the screen has been handed to
/// whoever is looking at it.
#[must_use]
pub fn secrets_sheet(names: &[String]) -> Sheet {
    Sheet {
        columns: columns(["NAME"], [Fit::Flex(Keeps::Start)]),
        rows: names
            .iter()
            .map(|name| SheetRow {
                key: name.clone(),
                cells: vec![name.clone()],
                tone: Tone::Plain,
                detail: vec![
                    Detail::said("name", name.as_str()),
                    Detail::said("value", "kept, never shown"),
                    Detail::said("used", "by every box whose recipe asks for it"),
                ],
            })
            .collect(),
        empty: "no secrets kept".to_owned(),
        summary: None,
    }
}

/// Summary of one host SSH entry for [`ssh_sheet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshRowInfo {
    pub alias: String,
    pub target: String,
    pub key: Option<String>,
    pub trusted: bool,
    pub proxy: Option<String>,
    pub is_default: bool,
    pub is_custom: bool,
}

#[must_use]
pub fn ssh_sheet(hosts: &[SshRowInfo]) -> Sheet {
    Sheet {
        columns: columns(
            ["HOST", "TARGET", "TRUST", "DEFAULT"],
            [
                Fit::Flex(Keeps::Start),
                Fit::Flex(Keeps::Start),
                Fit::Fixed,
                Fit::Fixed,
            ],
        ),
        rows: hosts
            .iter()
            .map(|h| {
                let (trust_word, tone) = if h.proxy.is_some() {
                    ("proxy", Tone::Bad)
                } else if h.trusted {
                    ("trusted", Tone::Good)
                } else {
                    ("untrusted", Tone::Dim)
                };
                let def = if h.is_default { "yes" } else { "-" };
                let source = if h.is_custom {
                    "wormhole ssh.toml"
                } else {
                    "~/.ssh/config"
                };
                let mut detail = vec![
                    Detail::said("host", h.alias.as_str()),
                    Detail::said("target", h.target.as_str()),
                    Detail::or_dash("key", h.key.as_deref()),
                    Detail::said("trust", trust_word).toned(tone),
                    Detail::said("default", def),
                    Detail::said("source", source),
                ];
                if let Some(proxy) = &h.proxy {
                    detail.push(
                        Detail::said("note", format!("{proxy} is not allowed in boxes"))
                            .toned(Tone::Bad),
                    );
                }
                SheetRow {
                    key: h.alias.clone(),
                    cells: vec![
                        h.alias.clone(),
                        h.target.clone(),
                        trust_word.to_owned(),
                        def.to_owned(),
                    ],
                    tone,
                    detail,
                }
            })
            .collect(),
        empty: "no SSH hosts found in ~/.ssh/config; press a to add one".to_owned(),
        summary: None,
    }
}

/// The host tab: the words and the verdict `wormhole doctor` prints.
#[must_use]
pub fn doctor_sheet(verdict: &crate::doctor::Verdict) -> Sheet {
    use crate::doctor::Outcome;
    Sheet {
        columns: columns(["PROBE", "RESULT"], [Fit::Fixed, Fit::Fixed]),
        rows: verdict
            .results
            .iter()
            .map(|result| {
                let (name, word) = (result.probe.name(), result.outcome.word());
                SheetRow {
                    key: name.to_owned(),
                    cells: vec![name.to_owned(), word.to_owned()],
                    tone: match result.outcome {
                        Outcome::Pass => Tone::Good,
                        Outcome::Fail(_) => Tone::Bad,
                        Outcome::Info(_) => Tone::Dim,
                    },
                    detail: vec![
                        Detail::said("probe", name),
                        Detail::said("result", word),
                        Detail::or_dash("detail", result.outcome.detail()),
                    ],
                }
            })
            .collect(),
        empty: "nothing probed yet".to_owned(),
        summary: Some(verdict.status.sentence().to_owned()),
    }
}

/// One line of the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub does: String,
    /// The exact command line this is, shown so the palette is not a
    /// second description of the tool. Empty for what no command does.
    pub command: String,
    pub action: Action,
}

impl Entry {
    fn new(does: &str, command: &str, action: Action) -> Entry {
        Entry {
            does: does.to_owned(),
            command: if command.is_empty() {
                String::new()
            } else {
                format!("wormhole {command}")
            },
            action,
        }
    }
}

impl Panel {
    /// Every command this tool has, bound to what the cursor is on.
    #[must_use]
    pub fn commands(&self) -> Vec<Entry> {
        let mut said = Vec::new();
        let mut add = |does: &str, command: &str, action: Action| {
            said.push(Entry::new(does, command, action));
        };
        let row = self.key().map(str::to_owned);

        add("start a box here", "box --new", Action::New);
        if let Some(entry) = self.here() {
            let id = entry.record.id.clone();
            if let Some(pid) = entry.running {
                add(
                    "join this box",
                    &format!("attach {id}"),
                    Action::Attach(id.clone()),
                );
                add(
                    "stop this box",
                    &format!("stop {id}"),
                    Action::Ask(Act::Stop(pid)),
                );
            } else {
                let (start, name) = (format!("box --id {id}"), format!("rename {id} NAME"));
                let (reset, remove) = (format!("reset {id}"), format!("remove {id}"));
                add(
                    "start this box again",
                    &start,
                    Action::Workspaces(id.clone()),
                );
                add("name this box", &name, Action::Name(id.clone()));
                add(
                    "empty this box's home",
                    &reset,
                    Action::Ask(Act::Reset(id.clone())),
                );
                add("take this box away", &remove, Action::Ask(Act::Remove(id)));
            }
        }
        add("every box", "ps --all", Action::Goto(Tab::Boxes));

        add("installed roles", "role list", Action::Goto(Tab::Roles));
        add("install a role", "role add DIR", Action::Install);
        if let (Tab::Roles, Some(name)) = (self.tab, &row) {
            let (show, remove) = (format!("role show {name}"), format!("role remove {name}"));
            add(
                "this role's whole recipe",
                &show,
                Action::Show(name.clone()),
            );
            add(
                "uninstall this role",
                &remove,
                Action::Ask(Act::Uninstall(name.clone())),
            );
        }

        add("what the store holds", "gc", Action::Goto(Tab::Store));
        let sweep = Action::Ask(Act::Sweep(self.widened));
        add("give back what is proven dead", "gc --delete", sweep);

        add("kept secrets", "secret list", Action::Goto(Tab::Secrets));
        add("keep a secret", "secret set NAME", Action::Keep);
        if let (Tab::Secrets, Some(name)) = (self.tab, &row) {
            let (remove, forget) = (format!("secret remove {name}"), Act::Forget(name.clone()));
            add("forget this secret", &remove, Action::Ask(forget));
        }

        add("ssh hosts", "ssh list", Action::Goto(Tab::Ssh));
        add("add a custom ssh host", "ssh add HOST", Action::AddSsh);
        if let (Tab::Ssh, Some(name)) = (self.tab, &row) {
            add(
                "verify and trust this ssh host",
                &format!("ssh trust {name}"),
                Action::TrustSsh(name.clone()),
            );
            add(
                "toggle default ssh host",
                &format!("ssh default {name}"),
                Action::Ask(Act::ToggleSshDefault(name.clone())),
            );
            add(
                "remove custom ssh host",
                &format!("ssh remove {name}"),
                Action::Ask(Act::RemoveSsh(name.clone())),
            );
        }
        if let Some(entry) = self.here() {
            let id = entry.record.id.clone();
            add(
                "configure ssh hosts for this box",
                &format!("ssh grant {id}"),
                Action::BoxSsh(id),
            );
        }

        add(
            "can this host run boxes",
            "doctor",
            Action::Goto(Tab::Doctor),
        );
        // Run as themselves, so what the line says is what happens.
        for (does, command) in [
            ("write a wormhole.toml here", "init"),
            ("build this recipe's image now", "build"),
        ] {
            add(does, command, Action::Run(vec![command.to_owned()]));
        }
        add(
            "the whole tool on one page",
            "help",
            Action::Read(crate::help::page()),
        );
        let version = format!("wormhole {}\n", crate::VERSION);
        add("which wormhole this is", "version", Action::Read(version));
        let keys = keys_page(self.tab.keys());
        add("the keys of this screen", "", Action::Read(keys));
        said
    }
}

/// What a start can be told, a line each, and under them the command
/// line they add up to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    fields: Vec<Field>,
    /// The field the cursor is on, or `fields.len()` for the line that
    /// starts.
    at: usize,
    editing: Option<Ask>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    label: &'static str,
    flag: &'static str,
    value: String,
    kind: Kind,
    /// What leaving it empty means.
    absent: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// One argument, as typed.
    Typed,
    /// One of a few answers, stepped through, not typed.
    Cycled(&'static [&'static str]),
    /// A command line, split into its words as a shell splits it.
    Command,
}

impl Field {
    fn new(label: &'static str, flag: &'static str, absent: &'static str) -> Field {
        Field {
            label,
            flag,
            value: String::new(),
            kind: Kind::Typed,
            absent,
        }
    }

    /// What is asked when this field is typed into.
    fn asked(&self) -> Ask {
        let rule = match self.kind {
            Kind::Command => " (quotes group, nothing expands)",
            Kind::Typed | Kind::Cycled(_) => "",
        };
        Ask::new(format!("{} {}{rule}:", self.flag, self.label)).filled(self.value.as_str())
    }

    /// Why this field cannot take `value`, when it cannot.
    fn refused(&self, value: &str) -> Option<String> {
        match self.kind {
            Kind::Command => words(value).err(),
            Kind::Typed | Kind::Cycled(_) => None,
        }
    }
}

/// `line` as the words a shell would make of it: quotes group, a backslash
/// takes the next character as it is, and nothing is expanded.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => match rest.next() {
                Some(next) => word.get_or_insert_default().push(next),
                None => {
                    return Err("the command ends in a backslash with nothing after it".to_owned());
                }
            },
            (Some('"'), '\\') if matches!(rest.peek(), Some('"' | '\\')) => {
                word.get_or_insert_default().extend(rest.next());
            }
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    if let Some(open) = quote {
        return Err(format!("a {open} in the command is never closed"));
    }
    words.extend(word);
    Ok(words)
}

/// `word` as it is typed to a shell to mean exactly itself.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        crate::shell_quote(word)
    }
}

/// What the login field offers, in the manifest's own words.
const LOGINS: &[&str] = &["", "none", "copy", "share"];

impl Form {
    /// A form for a start from `role`, running `product`. Both were
    /// picked on the way here, so they are shown already filled.
    #[must_use]
    pub fn new(role: Option<&str>, product: Option<&str>) -> Form {
        Form {
            fields: vec![
                Field {
                    value: role.unwrap_or_default().to_owned(),
                    ..Field::new("recipe", "--role", "this workspace's wormhole.toml")
                },
                Field {
                    value: product.unwrap_or_default().to_owned(),
                    ..Field::new("product", "--run", "the recipe's own")
                },
                Field::new("name", "--as", "none; the id names it"),
                Field {
                    kind: Kind::Cycled(LOGINS),
                    ..Field::new("login", "--credentials", "what the recipe says")
                },
                Field::new("variable", "--env", "only what the recipe declares"),
                Field {
                    kind: Kind::Command,
                    ..Field::new("instead of the agent", "--", "nothing; the agent runs")
                },
            ],
            at: 0,
            editing: None,
        }
    }

    /// What the start is given.
    fn argv(&self) -> Vec<String> {
        let mut argv = vec!["--new".to_owned()];
        for field in self.fields.iter().filter(|field| !field.value.is_empty()) {
            argv.push(field.flag.to_owned());
            match field.kind {
                Kind::Command => {
                    argv.extend(words(&field.value).expect("split when it was typed"));
                }
                Kind::Typed | Kind::Cycled(_) => argv.push(field.value.clone()),
            }
        }
        argv
    }

    /// The line a shell would split into exactly [`Form::argv`], so the
    /// screen cannot promise what the start is not given.
    fn command(&self) -> String {
        let words: Vec<String> = self.argv().iter().map(|word| quoted(word)).collect();
        format!("wormhole box {}", words.join(" "))
    }

    /// Enter on a field: type into it, or step it to its next answer.
    fn set(&mut self) {
        let field = &mut self.fields[self.at];
        match field.kind {
            Kind::Typed | Kind::Command => self.editing = Some(field.asked()),
            Kind::Cycled(answers) => {
                let at = answers.iter().position(|one| *one == field.value);
                answers[(at.unwrap_or(0) + 1) % answers.len()].clone_into(&mut field.value);
            }
        }
    }
}

impl Screen for Form {
    /// The arguments to start a box with, or nothing when backed out of.
    type Done = Option<Vec<String>>;

    fn view(&self) -> View<'_> {
        if let Some(asking) = &self.editing {
            return asking.view();
        }
        let mut rows: Vec<Row> = self
            .fields
            .iter()
            .map(|field| Row {
                cells: vec![
                    field.label.to_owned(),
                    if field.value.is_empty() {
                        field.absent.to_owned()
                    } else {
                        field.value.clone()
                    },
                ],
                tone: if field.value.is_empty() {
                    Tone::Dim
                } else {
                    Tone::Plain
                },
            })
            .collect();
        rows.push(Row {
            cells: vec!["start".to_owned(), self.command()],
            tone: Tone::Good,
        });
        View::List(ListView {
            heading: "start a box with:".to_owned(),
            columns: columns(["", ""], [Fit::Fixed, Fit::Flex(Keeps::Start)]),
            rows,
            selected: Some(self.at),
            hints: hints_for(on::FORM),
            ..ListView::default()
        })
    }

    fn update(&mut self, press: Press, seen: Seen) -> Step<Self::Done> {
        if let Some(asking) = &mut self.editing {
            match asking.update(press, seen) {
                Step::Stay | Step::Read(_) => {}
                Step::Done(None) => self.editing = None,
                Step::Done(Some(value)) => {
                    let field = &mut self.fields[self.at];
                    match field.refused(&value) {
                        Some(why) => asking.refuse(why),
                        None => {
                            field.value = value;
                            self.editing = None;
                        }
                    }
                }
            }
            return Step::Stay;
        }
        match command(press, on::FORM) {
            Some(Key::Quit | Key::Cancel) => Step::Done(None),
            Some(Key::Help) => Step::Read(keys_page(on::FORM)),
            Some(Key::Enter) if self.at == self.fields.len() => Step::Done(Some(self.argv())),
            Some(Key::Enter) => {
                self.set();
                Step::Stay
            }
            Some(key) => {
                self.at = step(self.at, self.fields.len(), seen.page, key);
                Step::Stay
            }
            None => Step::Stay,
        }
    }
}

/// One toggleable row in [`Checklist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckItem {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub checked: bool,
    pub tone: Tone,
}

/// A multi-select list: `space` toggles, `enter` applies, `q`/`esc` cancels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checklist {
    heading: String,
    items: Vec<CheckItem>,
    at: usize,
}

impl Checklist {
    #[must_use]
    pub fn new(heading: impl Into<String>, items: Vec<CheckItem>) -> Self {
        Self {
            heading: heading.into(),
            items,
            at: 0,
        }
    }

    fn selected_keys(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.key.clone())
            .collect()
    }
}

impl Screen for Checklist {
    type Done = Option<Vec<String>>;

    fn view(&self) -> View<'_> {
        let rows = self
            .items
            .iter()
            .map(|item| {
                let mark = if item.checked { "[x]" } else { "[ ]" };
                Row {
                    cells: vec![mark.to_owned(), item.label.clone(), item.detail.clone()],
                    tone: item.tone,
                }
            })
            .collect();
        View::List(ListView {
            heading: self.heading.clone(),
            columns: columns(
                ["", "HOST", "TARGET"],
                [Fit::Fixed, Fit::Flex(Keeps::Start), Fit::Flex(Keeps::Start)],
            ),
            rows,
            selected: (!self.items.is_empty()).then_some(self.at),
            empty: "no SSH hosts found in ~/.ssh/config; add one on the ssh tab".to_owned(),
            hints: hints_for(on::CHECK),
            ..ListView::default()
        })
    }

    fn update(&mut self, press: Press, seen: Seen) -> Step<Self::Done> {
        match command(press, on::CHECK) {
            Some(Key::Quit | Key::Cancel) => Step::Done(None),
            Some(Key::Help) => Step::Read(keys_page(on::CHECK)),
            Some(Key::Enter) => Step::Done(Some(self.selected_keys())),
            Some(Key::Toggle) => {
                if let Some(item) = self.items.get_mut(self.at) {
                    item.checked = !item.checked;
                }
                Step::Stay
            }
            Some(key) if !self.items.is_empty() => {
                self.at = step(self.at, self.items.len() - 1, seen.page, key);
                Step::Stay
            }
            _ => Step::Stay,
        }
    }
}

/// One line of text being typed: a name for a box, a role to install, a
/// secret to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    label: String,
    value: String,
    /// Drawn as stars: a secret on the screen has been handed to whoever
    /// is looking at it.
    masked: bool,
    /// Why the value as typed cannot be used.
    refusal: Option<String>,
}

impl Ask {
    fn new(label: impl Into<String>) -> Ask {
        Ask {
            label: label.into(),
            value: String::new(),
            masked: false,
            refusal: None,
        }
    }

    /// Which role to install.
    #[must_use]
    pub fn role() -> Ask {
        Ask::new("install the role in which directory?")
    }

    /// Which variable a kept secret is for.
    #[must_use]
    pub fn secret() -> Ask {
        Ask::new("keep a value for which variable?")
    }

    /// Custom SSH host (`[user@]host[:port]`) to add to `~/.config/wormhole/ssh.toml`.
    #[must_use]
    pub fn ssh_host() -> Ask {
        Ask::new("add SSH host ([user@]host[:port]):")
    }

    /// The value of the secret `name`, never drawn.
    #[must_use]
    pub fn secret_value(name: &str) -> Ask {
        Ask {
            masked: true,
            ..Ask::new(format!("{name}, kept for every box:"))
        }
    }

    /// What to call the box `id`.
    #[must_use]
    pub fn alias(id: &str) -> Ask {
        Ask::new(format!("name box {id}:"))
    }

    fn filled(self, value: impl Into<String>) -> Ask {
        Ask {
            value: value.into(),
            ..self
        }
    }

    /// Says why the answer just given cannot be used, and keeps it on the
    /// screen to be changed.
    pub fn refuse(&mut self, why: impl Into<String>) {
        self.refusal = Some(why.into());
    }
}

impl Screen for Ask {
    /// What was typed, or nothing when backed out of.
    type Done = Option<String>;

    fn view(&self) -> View<'_> {
        let shown = if self.masked {
            "*".repeat(self.value.chars().count())
        } else {
            self.value.clone()
        };
        View::List(ListView {
            heading: self.label.clone(),
            columns: columns([""], [Fit::Flex(Keeps::End)]),
            rows: vec![Row {
                cells: vec![format!("{shown}_")],
                tone: Tone::Plain,
            }],
            selected: Some(0),
            note: self.refusal.as_ref().map(|why| Note {
                text: why.clone(),
                level: Level::Refusal,
            }),
            hints: hints_for(on::ASK),
            ..ListView::default()
        })
    }

    fn update(&mut self, press: Press, _: Seen) -> Step<Self::Done> {
        self.refusal = None;
        match (command(press, on::ASK), press) {
            // An empty answer is no answer.
            (Some(Key::Enter), _) if !self.value.is_empty() => {
                return Step::Done(Some(self.value.clone()));
            }
            (Some(Key::Cancel), _) => return Step::Done(None),
            (_, Press::Backspace) => {
                self.value.pop();
            }
            (_, Press::Typed(c)) => self.value.push(c),
            _ => {}
        }
        Step::Stay
    }
}

/// A block of text to read: something to agree to, or something to have
/// read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    text: String,
    /// The bindings of the page: only one to agree to offers `enter`.
    on: u16,
    at: usize,
}

impl Reader {
    /// A text that `enter` agrees to.
    #[must_use]
    pub fn confirm(text: impl Into<String>) -> Reader {
        Reader {
            text: text.into(),
            on: on::CONFIRM,
            at: 0,
        }
    }

    /// A text with nothing to agree to.
    #[must_use]
    pub fn message(text: impl Into<String>) -> Reader {
        Reader {
            on: on::MESSAGE,
            ..Reader::confirm(text)
        }
    }
}

impl Screen for Reader {
    /// Whether what was read was agreed to.
    type Done = bool;

    fn view(&self) -> View<'_> {
        View::Text {
            text: &self.text,
            at: self.at,
            hints: hints_for(self.on),
        }
    }

    fn update(&mut self, press: Press, seen: Seen) -> Step<bool> {
        match command(press, self.on) {
            Some(Key::Enter) => Step::Done(true),
            Some(Key::Quit) => Step::Done(false),
            Some(Key::Help) => Step::Read(keys_page(self.on)),
            Some(key) => {
                self.at = step(self.at.min(seen.last), seen.last, seen.page, key);
                Step::Stay
            }
            None => Step::Stay,
        }
    }
}

/// One file a recipe supplies to the box, as the approval screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFile {
    /// The path as the manifest writes it, or `rules/<name>` for a rule.
    pub path: String,
    pub content: String,
}

/// The effective facts of a start that the approval screen shows. They can
/// differ from the manifest: a login chosen for this start, hosts granted
/// through the host store, a command in place of the agent, and the files
/// the recipe supplies.
#[derive(Debug, Clone)]
pub struct Preview<'a> {
    pub manifest: &'a Manifest,
    pub source: &'a str,
    pub image_ready: bool,
    pub credentials: crate::manifest::Credentials,
    /// Every host the box will be able to sign in to, manifest and host grants.
    pub ssh_hosts: &'a [String],
    /// The explicit key path the manifest names, when it names one.
    pub ssh_key: Option<&'a str>,
    /// Names added with `--env` for this start.
    pub env_extra: &'a [String],
    /// A command run instead of the agent, when the start gave one.
    pub command: Option<&'a [String]>,
    /// The files the recipe supplies, which run or are read inside the box.
    pub files: &'a [PreviewFile],
}

impl<'a> Preview<'a> {
    /// The facts a manifest alone settles: no overrides, no host-side grants.
    #[must_use]
    pub fn new(manifest: &'a Manifest, source: &'a str, image_ready: bool) -> Self {
        let ssh = manifest.access.ssh.as_ref();
        Self {
            manifest,
            source,
            image_ready,
            credentials: manifest.access.credentials,
            ssh_hosts: ssh.map_or(&[][..], |ssh| ssh.hosts.as_slice()),
            ssh_key: ssh.and_then(|ssh| ssh.key.as_deref()),
            env_extra: &[],
            command: None,
            files: &[],
        }
    }
}

/// Everything the box will see, on one screen, before anything starts.
/// What is absent reads as absent: a skipped line would hide exactly
/// what the user came to check.
#[must_use]
pub fn preview(view: &Preview<'_>) -> String {
    let manifest = view.manifest;
    let source = view.source;
    let image_ready = view.image_ready;
    let mut text = format!("manifest: {source}\n");
    if let Some(name) = &manifest.name {
        text.push_str(&format!("name: {name}\n"));
    }
    match manifest.agent.run.as_slice() {
        [] => text.push_str("agent: none\n"),
        names => {
            text.push_str(&format!("agent: {}", names.join(", ")));
            if names.len() == 1
                && let Some(model) = &manifest.agent.model
            {
                text.push_str(&format!(" (model {model})"));
            }
            text.push('\n');
        }
    }
    if let Some(command) = view.command {
        text.push_str(&format!("instead of the agent: {}\n", command.join(" ")));
    }
    text.push_str("\nthe box will see:\n");
    text.push_str("  workspace (read-write)\n");
    let access = &manifest.access;
    let git = crate::mount_plan::GIT;
    if access.writable.iter().all(|path| path != git) {
        text.push_str("  .git: read-only\n");
    }
    text.push_str(match access.network {
        crate::manifest::Network::Own => {
            "  network: its own: the internet, nothing of this machine\n"
        }
        crate::manifest::Network::Host => {
            "  network: this machine's, every service on it in reach\n"
        }
    });
    if access.grants.is_empty() && access.writable.is_empty() {
        text.push_str("  grants: none\n");
    }
    for grant in &access.grants {
        text.push_str(&format!("  {grant} (read-only)\n"));
    }
    for path in &access.writable {
        text.push_str(&format!("  {path} (read-write)\n"));
    }
    text.push_str(&format!(
        "  host CA bundle: {}\n",
        if manifest.access.host_ca {
            "trusted"
        } else {
            "not shared"
        }
    ));
    match manifest.access.dns {
        Some(dns) => text.push_str(&format!("  dns: {dns}\n")),
        None => text.push_str("  dns: the host's resolver\n"),
    }
    // What the agent logs in with is the one host secret a box can be
    // handed; a preview that hid it would understate exactly the thing
    // this screen exists to show.
    text.push_str(match view.credentials {
        crate::manifest::Credentials::None => "  credentials: none — /login in the box\n",
        crate::manifest::Credentials::Copy => {
            "  credentials: copy — the host's login, copied once\n"
        }
        crate::manifest::Credentials::Share => {
            "  credentials: share — the host's login file, bound read-write\n"
        }
    });
    if view.ssh_hosts.is_empty() {
        text.push_str("  ssh: no key\n");
    } else {
        text.push_str(&format!(
            "  ssh: {} signs in to {} only; the key stays on this machine\n",
            view.ssh_key.unwrap_or("host ssh key"),
            view.ssh_hosts.join(", ")
        ));
    }
    text.push_str(match manifest.agent.resume {
        crate::manifest::Resume::Here => "  home: kept per box; each workspace starts its own\n",
        crate::manifest::Resume::Anywhere => {
            "  home: one for every workspace; each sees what the others left\n"
        }
    });
    if manifest.env.is_empty() && view.env_extra.is_empty() {
        text.push_str("\nenv: none\n");
    } else {
        text.push_str("\nenv:\n");
        for (name, declared) in &manifest.env {
            match &declared.fixed {
                Some(fixed) => text.push_str(&format!("  {name} = {fixed}\n")),
                None if declared.ask => text.push_str(&format!(
                    "  {name} (host value, else asked once and kept for every box)\n"
                )),
                None if declared.default.is_empty() => {
                    text.push_str(&format!("  {name} (host value, empty default)\n"));
                }
                None => text.push_str(&format!(
                    "  {name} (host value, default {})\n",
                    declared.default
                )),
            }
        }
        for name in view.env_extra {
            text.push_str(&format!("  {name} (from --env for this start)\n"));
        }
    }
    text.push('\n');
    match &manifest.agent.preflight {
        Some(hook) => text.push_str(&format!("preflight: {hook}\n")),
        None => text.push_str("preflight: none\n"),
    }
    match &manifest.agent.instructions {
        Some(file) => text.push_str(&format!("instructions: {file}\n")),
        None => text.push_str("instructions: built-in only\n"),
    }
    match &manifest.agent.rules {
        Some(dir) => text.push_str(&format!("rules: {dir}\n")),
        None => text.push_str("rules: none\n"),
    }
    if !view.files.is_empty() {
        text.push_str("\nfiles the recipe supplies (read inside the box):\n");
        for file in view.files {
            text.push_str(&format!("--- {} ---\n", file.path));
            text.push_str(&file.content);
            if !file.content.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("--- end {} ---\n", file.path));
        }
    }
    text.push_str(&format!(
        "image: {}\n",
        if image_ready {
            "ready"
        } else {
            "not built — will build first"
        }
    ));
    // What the image is made of, last because it is the longest and the
    // only part that runs commands. A preview that showed the grants and
    // hid these lines would be the shape of diligence without its
    // substance: for a role somebody else wrote, this is the screen.
    text.push_str(&format!(
        "\nbuilt from:\n  {}\n  sha256 {}\n",
        manifest.image.base, manifest.image.base_sha256
    ));
    let packages = crate::recipe::packages(&manifest.image);
    if packages.is_empty() {
        text.push_str("  packages: none\n");
    } else {
        text.push_str(&format!("  packages: {}\n", packages.join(" ")));
    }
    // A build line that reads `tar -xzf /tmp/rtk.tar.gz` says nothing
    // about where those bytes came from, so the URL and the digest are
    // named beside the command that consumes them.
    for artifact in &manifest.image.artifacts {
        text.push_str(&format!(
            "  fetched: {}\n    sha256 {}\n    into {}\n",
            artifact.url, artifact.sha256, artifact.into
        ));
    }
    if manifest.image.build.is_empty() {
        text.push_str("  build: nothing runs\n");
    } else {
        text.push_str("  build:\n");
        for line in &manifest.image.build {
            text.push_str(&format!("    {line}\n"));
        }
    }
    text
}

/// What a start in a workspace the box has never served has to be read
/// before it happens: `wormhole box --id X` typed in a new tree widens a
/// box's reach, and a keystroke must not do it more quietly.
pub fn widening(id: &str, here: &Path) -> String {
    format!(
        "box {id} has never run in {}.\n\
         Starting it here points its kept home — its history, its logins, \
         whatever it installed — at this tree, and adds this tree to the \
         list it can be resumed in.\n",
        here.display()
    )
}

/// Products a start should offer a pick for. `None` when there is
/// nothing to choose: no agent, or only one.
#[must_use]
pub fn pick_run(manifest: &Manifest) -> Option<&[String]> {
    let names = manifest.agent.run.as_slice();
    (names.len() > 1).then_some(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// `top` goes before `[image]`, `image` after its base.
    fn manifest(top: &str, image: &str) -> crate::manifest::Manifest {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let version = crate::manifest::VERSION;
        crate::manifest::parse(&format!(
            "version = {version}\n{top}[image]\nbase = \"https://x.test/r.tar.gz\"\nbase_sha256 = \"{digest}\"\n{image}"
        ))
        .expect("valid manifest")
    }

    /// A draw with a screenful of rows, so a test about a key is not also
    /// a test about how far a page moves.
    const ROOMY: Seen = Seen { page: 56, last: 0 };

    fn there(_: &Path) -> bool {
        true
    }

    fn view_of(panel: &Panel) -> ListView {
        panel.view(0, &there)
    }

    fn list_of(screen: &impl Screen) -> ListView {
        match screen.view() {
            View::List(list) => list,
            View::Text { .. } => panic!("a text, not a list"),
        }
    }

    fn note_of(panel: &Panel) -> String {
        view_of(panel)
            .note
            .map(|note| note.text)
            .unwrap_or_default()
    }

    fn level_of(panel: &Panel) -> Option<Level> {
        view_of(panel).note.map(|note| note.level)
    }

    /// Every word of a list, for the assertions that do not care where on
    /// it something is.
    fn text_of(list: &ListView) -> String {
        let mut said = format!("{}\n", list.heading);
        if list.rows.is_empty() {
            said.push_str(&list.empty);
        }
        for row in &list.rows {
            said.push_str(&row.cells.join(" "));
            said.push('\n');
        }
        for one in &list.detail {
            said.push_str(&format!("{} {}\n", one.name, one.value));
        }
        for notice in &list.notices {
            said.push_str(notice);
            said.push('\n');
        }
        if let Some(note) = &list.note {
            said.push_str(&note.text);
            said.push('\n');
        }
        for hint in &list.hints {
            said.push_str(&format!("{} {}  ", hint.cap, hint.does));
        }
        said
    }

    fn items(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_picker_moves_chooses_and_goes_back() {
        let mut picker = Picker::new(NEW_HEADING, items(&["workspace", "role alphaca"]));
        assert_eq!(picker.update(Press::Typed('j'), ROOMY), Step::Stay);
        assert_eq!(picker.update(Press::Enter, ROOMY), Step::Done(Some(1)));
        assert_eq!(picker.update(Press::Typed('k'), ROOMY), Step::Stay);
        assert_eq!(picker.update(Press::Enter, ROOMY), Step::Done(Some(0)));
        assert_eq!(picker.update(Press::Typed('q'), ROOMY), Step::Done(None));
    }

    #[test]
    fn the_picker_says_what_it_is_choosing_and_marks_the_selection() {
        let mut picker = Picker::new(RUN_HEADING, items(&["claude", "grok"]));
        picker.update(Press::Typed('j'), ROOMY);
        let list = list_of(&picker);
        assert_eq!(list.heading, "run as:");
        assert_eq!(list.rows[0].cells, ["claude"]);
        assert_eq!(list.rows[1].cells, ["grok"]);
        assert_eq!(list.selected, Some(1));
        assert!(text_of(&list).contains("enter choose"), "{list:?}");
    }

    #[test]
    fn a_picker_can_start_on_the_item_a_silent_choice_would_take() {
        let mut picker =
            Picker::new(WHERE_HEADING, items(&["/w/a", "/w/b", "/w/c"])).starting_at(1);
        assert_eq!(list_of(&picker).selected, Some(1));
        assert_eq!(picker.update(Press::Enter, ROOMY), Step::Done(Some(1)));
    }

    /// What is picked is a place in the list handed over, whatever the
    /// filter left on the screen.
    #[test]
    fn a_filtered_picker_still_picks_by_the_place_in_the_whole_list() {
        let mut picker = Picker::new(NEW_HEADING, items(&["workspace", "role java", "role go"]));
        picker.update(Press::Typed('/'), ROOMY);
        for c in "go".chars() {
            assert_eq!(picker.update(Press::Typed(c), ROOMY), Step::Stay);
        }
        let list = list_of(&picker);
        assert_eq!(list.rows.len(), 1);
        assert!(list.heading.ends_with("/go_"), "{}", list.heading);
        picker.update(Press::Enter, ROOMY);
        assert!(
            list_of(&picker).heading.contains("1 of 3"),
            "{}",
            list_of(&picker).heading
        );
        assert_eq!(picker.update(Press::Enter, ROOMY), Step::Done(Some(2)));
    }

    #[test]
    fn the_preview_shows_effective_choices_and_the_files_a_recipe_supplies() {
        let recipe = manifest(
            "[agent]\nrun = \"claude\"\npreflight = \"hooks/preflight.sh\"\n",
            "",
        );
        let files = vec![PreviewFile {
            path: "hooks/preflight.sh".to_owned(),
            content: "echo ran-before-agent\n".to_owned(),
        }];
        let ssh_hosts = vec!["github.com".to_owned()];
        let env_extra = vec!["TOKEN".to_owned()];
        let command = vec!["/bin/sh".to_owned(), "-c".to_owned(), "id".to_owned()];
        let view = Preview {
            manifest: &recipe,
            source: "role demo",
            image_ready: false,
            credentials: crate::manifest::Credentials::Share,
            ssh_hosts: &ssh_hosts,
            ssh_key: None,
            env_extra: &env_extra,
            command: Some(&command),
            files: &files,
        };
        let text = preview(&view);
        for expected in [
            "credentials: share — the host's login file, bound read-write",
            "ssh: host ssh key signs in to github.com only",
            "instead of the agent: /bin/sh -c id",
            "  TOKEN (from --env for this start)",
            "--- hooks/preflight.sh ---",
            "echo ran-before-agent",
            "--- end hooks/preflight.sh ---",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn a_loading_tab_says_so_until_its_sheet_arrives() {
        let mut panel = Panel::default();
        panel.loading(Tab::Roles);
        panel.goto(Tab::Roles);
        assert_eq!(level_of(&panel), Some(Level::Busy));
        let loading = view_of(&panel);
        assert_eq!(loading.empty, "loading…");
        panel.show(
            Tab::Roles,
            Sheet {
                empty: "no roles installed".to_owned(),
                ..Sheet::default()
            },
        );
        assert_eq!(level_of(&panel), None);
        assert_eq!(view_of(&panel).empty, "no roles installed");
    }

    #[test]
    fn the_preview_says_what_each_recipe_gives_the_box() {
        let artifact_sha = "b".repeat(64);
        let cases = [
            (
                "every grant set",
                manifest(
                    concat!(
                        "name = \"Alphaca\"\n",
                        "[agent]\n",
                        "run = \"claude\"\n",
                        "model = \"claude-fable-5\"\n",
                        "instructions = \"ROLE.md\"\n",
                        "preflight = \"hooks/preflight.sh\"\n",
                        "rules = \"rules\"\n",
                        "[access]\n",
                        "grants = [\"~/some/path\"]\n",
                        "writable = [\"~/scratch\"]\n",
                        "dns = \"1.1.1.1\"\n",
                        "host_ca = true\n",
                        "credentials = \"copy\"\n",
                        "[access.ssh]\nkey = \"~/.ssh/git\"\n",
                        "hosts = [\"github.com\", \"gitlab.example.com\"]\n",
                        "[env.SHELL]\nfixed = \"/bin/bash\"\n",
                        "[env.ANTHROPIC_API_KEY]\ndefault = \"\"\n",
                        "[env.TOKEN]\nask = true\n",
                    ),
                    "",
                ),
                true,
                vec![
                    "role alphaca",
                    "Alphaca",
                    "claude",
                    "claude-fable-5",
                    "workspace (read-write)",
                    ".git: read-only",
                    "network: its own: the internet, nothing of this machine",
                    "~/some/path (read-only)",
                    "~/scratch (read-write)",
                    "host CA bundle: trusted",
                    "dns: 1.1.1.1",
                    "credentials: copy — the host's login, copied once",
                    "ssh: ~/.ssh/git signs in to github.com, gitlab.example.com only; \
                     the key stays on this machine",
                    "SHELL = /bin/bash",
                    "ANTHROPIC_API_KEY (host value, empty default)",
                    "TOKEN (host value, else asked once and kept for every box)",
                    "preflight: hooks/preflight.sh",
                    "instructions: ROLE.md",
                    "rules: rules",
                    "image: ready",
                    "home: kept per box; each workspace starts its own",
                ],
                vec![
                    "TOKEN (host value, empty default)",
                    "grants: none",
                    "env: none",
                    "preflight: none",
                    "rules: none",
                ],
            ),
            (
                "nothing granted reads as none",
                manifest("", ""),
                false,
                vec![
                    "grants: none",
                    "host CA bundle: not shared",
                    "dns: the host's resolver",
                    "credentials: none — /login in the box",
                    "ssh: no key",
                    "env: none",
                    "preflight: none",
                    "rules: none",
                    "image: not built",
                    "packages: none",
                    "build: nothing runs",
                ],
                vec![],
            ),
            (
                "one home for every workspace",
                manifest("[agent]\nrun = \"claude\"\nresume = \"anywhere\"\n", ""),
                true,
                vec!["home: one for every workspace; each sees what the others left"],
                vec![],
            ),
            (
                "several products",
                manifest("[agent]\nrun = [\"claude\", \"codex\", \"grok\"]\n", ""),
                false,
                vec!["agent: claude, codex, grok"],
                vec!["model"],
            ),
            (
                "the shell the image is built by",
                manifest(
                    "[agent]\nrun = \"claude\"\n",
                    concat!(
                        "packages = [\"git\", \"nodejs\"]\n",
                        "build = [\"wget -qO /tmp/x https://x.test/x\", \"sh /tmp/x\"]\n",
                    ),
                ),
                false,
                vec![
                    "https://x.test/r.tar.gz",
                    "0123456789abcdef",
                    "git",
                    "nodejs",
                    "wget -qO /tmp/x https://x.test/x",
                    "sh /tmp/x",
                ],
                vec![],
            ),
            (
                "an artifact the build is handed",
                manifest(
                    "",
                    &format!(
                        "build = [\"tar -xzf /tmp/rtk.tar.gz\"]\n\
                         [[image.artifact]]\nurl = \"https://x.test/rtk.tar.gz\"\n\
                         sha256 = \"{artifact_sha}\"\ninto = \"/tmp/rtk.tar.gz\"\n"
                    ),
                ),
                false,
                vec![
                    "https://x.test/rtk.tar.gz",
                    artifact_sha.as_str(),
                    "into /tmp/rtk.tar.gz",
                ],
                vec![],
            ),
        ];
        for (case, recipe, image_ready, present, absent) in cases {
            let view = preview(&Preview::new(&recipe, "role alphaca", image_ready));
            for expected in present {
                assert!(
                    view.contains(expected),
                    "{case}: missing {expected:?} in:\n{view}"
                );
            }
            for unexpected in absent {
                assert!(
                    !view.contains(unexpected),
                    "{case}: {unexpected:?} in:\n{view}"
                );
            }
        }
    }

    #[test]
    fn pick_run_offers_a_choice_only_between_several_products() {
        for (case, top, offered) in [
            ("no agent", "", None),
            ("one product", "[agent]\nrun = \"claude\"\n", None),
            (
                "three products",
                "[agent]\nrun = [\"claude\", \"codex\", \"grok\"]\n",
                Some(items(&["claude", "codex", "grok"])),
            ),
        ] {
            let recipe = manifest(top, "");
            assert_eq!(pick_run(&recipe).map(<[String]>::to_vec), offered, "{case}");
        }
    }

    #[test]
    fn widening_a_box_says_which_tree_and_what_it_means() {
        let said = widening("a3f9c1e40b2d", Path::new("/home/me/other"));
        assert!(said.contains("a3f9c1e40b2d"), "{said}");
        assert!(said.contains("/home/me/other"), "{said}");
        assert!(said.contains("never run"), "{said}");
    }

    /// A scan from pids: `Some` is a running box, `None` an idle one.
    fn scan(pids: &[Option<u32>]) -> Scan {
        scan_of(&pids.iter().map(|pid| (*pid, 0)).collect::<Vec<_>>())
    }

    /// The same, where each box also has a time it last ran, which is
    /// what the list is sorted by.
    fn scan_of(boxes: &[(Option<u32>, u64)]) -> Scan {
        Scan {
            boxes: boxes
                .iter()
                .enumerate()
                .map(|(n, (pid, started))| Listing {
                    record: home::Record {
                        key: format!("w-{n:012x}"),
                        id: format!("{n:012x}"),
                        workspace: PathBuf::from("/w"),
                        earlier: Vec::new(),
                        role: None,
                        source: None,
                        alias: None,
                        name: None,
                        agent: None,
                        ssh_hosts: None,
                        created_unix: 0,
                        started_unix: *started,
                    },
                    running: *pid,
                })
                .collect(),
            problems: Vec::new(),
        }
    }

    fn boxes(pids: &[Option<u32>]) -> Panel {
        let mut panel = Panel::default();
        panel.refresh(scan(pids));
        panel
    }

    fn running(pids: &[u32]) -> Panel {
        boxes(&pids.iter().copied().map(Some).collect::<Vec<_>>())
    }

    /// The id of the box the cursor is on.
    fn on_box(panel: &Panel) -> Option<&str> {
        panel.here().map(|entry| entry.record.id.as_str())
    }

    #[test]
    fn the_box_table_says_how_every_one_of_its_columns_gives_way() {
        assert_eq!(home::list_header().len(), BOX_FITS.len());
        let titles: Vec<String> = view_of(&running(&[1]))
            .columns
            .into_iter()
            .map(|column| column.title)
            .collect();
        assert_eq!(titles, home::list_header());
    }

    #[test]
    fn no_command_on_the_palette_acts_before_it_has_asked() {
        for panel in [running(&[1]), boxes(&[None])] {
            for entry in panel.commands() {
                assert!(
                    !matches!(entry.action, Action::Do(_)),
                    "{} acts without asking",
                    entry.command
                );
            }
        }
    }

    #[test]
    fn the_palette_shows_each_command_beside_what_it_does() {
        let panel = boxes(&[None]);
        let list = list_of(&Picker::commands(&panel.commands()));
        assert_eq!(list.heading, COMMANDS_HEADING);
        assert!(
            list.rows
                .iter()
                .any(|row| row.cells == ["take this box away", "wormhole remove 000000000000"]),
            "{list:?}"
        );
    }

    #[test]
    fn the_cursor_stays_inside_the_list() {
        let mut panel = running(&[1, 2]);
        assert_eq!(panel.update(Press::Typed('k'), ROOMY), Action::Redraw);
        assert_eq!(on_box(&panel), Some("000000000000"));
        panel.update(Press::Typed('j'), ROOMY);
        panel.update(Press::Typed('j'), ROOMY);
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(on_box(&panel), Some("000000000001"));
    }

    /// The list is sorted by when each box last ran and rescanned once a
    /// second, and `d` does not ask: a cursor that followed its row and
    /// not its box would stop whichever box took the row.
    #[test]
    fn a_refresh_that_reorders_the_list_keeps_the_cursor_on_the_same_box() {
        let mut panel = Panel::default();
        panel.refresh(scan_of(&[(Some(10), 100), (Some(20), 50)]));
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(on_box(&panel), Some("000000000001"));
        let mut swapped = scan_of(&[(Some(10), 300), (Some(20), 50)]);
        swapped.boxes.reverse();
        panel.refresh(swapped);
        assert_eq!(on_box(&panel), Some("000000000001"));
        assert_eq!(view_of(&panel).selected, Some(0));
        assert_eq!(
            panel.update(Press::Typed('d'), ROOMY),
            Action::Do(Act::Stop(20))
        );
    }

    #[test]
    fn a_refresh_that_drops_the_selected_box_leaves_the_cursor_where_it_was() {
        let mut panel = running(&[10, 20, 30]);
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(on_box(&panel), Some("000000000001"));
        let mut left = scan(&[Some(10), Some(20), Some(30)]);
        left.boxes.remove(1);
        panel.refresh(left);
        assert_eq!(on_box(&panel), Some("000000000002"));
    }

    #[test]
    fn enter_attaches_and_d_stops_the_selected_box() {
        let mut panel = running(&[10, 20]);
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(
            panel.update(Press::Enter, ROOMY),
            Action::Attach("000000000001".to_owned())
        );
        assert_eq!(
            panel.update(Press::Typed('d'), ROOMY),
            Action::Do(Act::Stop(20))
        );
    }

    #[test]
    fn enter_on_an_idle_box_asks_which_workspace_to_start_it_in() {
        let mut panel = boxes(&[Some(10), None]);
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(
            panel.update(Press::Enter, ROOMY),
            Action::Workspaces("000000000001".to_owned())
        );
    }

    #[test]
    fn an_empty_list_only_redraws_on_keys_that_need_a_box() {
        let mut panel = running(&[]);
        for key in [Press::Enter, Press::Typed('d'), Press::Typed('N')] {
            assert_eq!(panel.update(key, ROOMY), Action::Redraw);
        }
        for key in [Press::Typed('x'), Press::Typed('r')] {
            assert_eq!(panel.update(key, ROOMY), Action::Redraw);
            assert_eq!(note_of(&panel), "");
        }
        assert_eq!(panel.update(Press::Typed('q'), ROOMY), Action::Quit);
    }

    /// A key the panel knows but cannot act on must not look like a key
    /// it does not know.
    #[test]
    fn d_on_an_idle_box_says_why_and_kills_nothing() {
        let mut panel = boxes(&[None]);
        assert_eq!(panel.update(Press::Typed('d'), ROOMY), Action::Redraw);
        assert!(
            note_of(&panel).contains("not running"),
            "{}",
            note_of(&panel)
        );
        assert_eq!(level_of(&panel), Some(Level::Refusal));
    }

    #[test]
    fn a_running_box_is_not_renamed_and_an_idle_one_is_asked_a_name() {
        let mut panel = boxes(&[Some(7), None]);
        assert_eq!(panel.update(Press::Typed('N'), ROOMY), Action::Redraw);
        assert!(note_of(&panel).contains("running"), "{}", note_of(&panel));
        assert_eq!(level_of(&panel), Some(Level::Refusal));
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(
            panel.update(Press::Typed('N'), ROOMY),
            Action::Name("000000000001".to_owned())
        );
    }

    #[test]
    fn an_act_says_what_it_came_to() {
        let mut panel = boxes(&[None]);
        for (act, word) in [
            (Act::Stop(7), "stopping"),
            (Act::Remove("000000000000".to_owned()), "removed"),
            (Act::Reset("000000000000".to_owned()), "reset"),
        ] {
            panel.acted(&act, Ok(()));
            let note = view_of(&panel).note.expect("a note");
            assert!(note.text.contains(word), "{note:?}");
            assert_eq!(note.level, Level::Info);
        }
        panel.acted(
            &Act::Stop(7),
            Err("cannot stop the box's init 7: EPERM".to_owned()),
        );
        let note = view_of(&panel).note.expect("a note");
        assert!(note.text.contains("EPERM"), "{note:?}");
        assert_eq!(note.level, Level::Refusal);
    }

    #[test]
    fn x_asks_before_it_removes_and_y_is_what_answers() {
        let mut panel = boxes(&[None]);
        assert_eq!(panel.update(Press::Typed('x'), ROOMY), Action::Redraw);
        let note = view_of(&panel).note.expect("a question");
        assert!(note.text.contains("remove box 000000000000"), "{note:?}");
        assert!(note.text.contains("y confirm"), "{note:?}");
        assert_eq!(note.level, Level::Question);
        assert_eq!(
            panel.update(Press::Typed('y'), ROOMY),
            Action::Do(Act::Remove("000000000000".to_owned()))
        );
    }

    #[test]
    fn r_asks_before_it_empties_a_box_and_says_what_it_keeps() {
        let mut panel = boxes(&[None]);
        assert_eq!(panel.update(Press::Typed('r'), ROOMY), Action::Redraw);
        assert!(note_of(&panel).contains("reset box 000000000000"));
        assert!(note_of(&panel).contains("keeps its id"));
        assert_eq!(
            panel.update(Press::Typed('y'), ROOMY),
            Action::Do(Act::Reset("000000000000".to_owned()))
        );
    }

    #[test]
    fn any_key_but_y_cancels_the_question_and_never_leaves_the_panel() {
        for (case, press) in [
            ("j", Press::Typed('j')),
            ("q", Press::Typed('q')),
            ("esc", Press::Escape),
            ("Y", Press::Typed('Y')),
        ] {
            let mut panel = boxes(&[None]);
            panel.update(Press::Typed('x'), ROOMY);
            assert_eq!(panel.update(press, ROOMY), Action::Redraw, "{case}");
            assert!(
                note_of(&panel).contains("cancelled"),
                "{case}: {}",
                note_of(&panel)
            );
            assert_eq!(
                panel.update(Press::Typed('y'), ROOMY),
                Action::Redraw,
                "{case}: the question outlived its answer"
            );
        }
    }

    /// Both touch the home a running agent is writing to.
    #[test]
    fn a_running_box_is_neither_removed_nor_reset_and_the_screen_says_why() {
        for key in [Press::Typed('x'), Press::Typed('r')] {
            let mut panel = boxes(&[Some(7)]);
            assert_eq!(panel.update(key, ROOMY), Action::Redraw);
            assert!(
                note_of(&panel).contains("running; d stops it first"),
                "{}",
                note_of(&panel)
            );
            assert_eq!(level_of(&panel), Some(Level::Refusal), "{key:?}");
            assert_eq!(panel.update(Press::Typed('y'), ROOMY), Action::Redraw);
        }
    }

    const SCREENS: [u16; 10] = [
        on::BOXES,
        on::ROLES,
        on::STORE,
        on::SECRETS,
        on::DOCTOR,
        on::PICK,
        on::CONFIRM,
        on::MESSAGE,
        on::FORM,
        on::ASK,
    ];

    #[test]
    fn every_keycap_a_screen_shows_is_a_key_that_screen_answers_to() {
        for screen in SCREENS {
            for binding in BINDINGS.iter().filter(|b| b.on & screen != 0) {
                assert_eq!(
                    command(binding.press, screen),
                    Some(binding.key),
                    "{} {} is taken by another binding on {screen:b}",
                    binding.cap,
                    binding.does
                );
            }
            for hint in hints_for(screen) {
                assert!(
                    BINDINGS.iter().any(|binding| binding.cap == hint.cap
                        && binding.does == hint.does
                        && binding.on & screen != 0),
                    "{hint:?} is no binding of {screen:b}"
                );
            }
            let page = keys_page(screen);
            for binding in BINDINGS.iter().filter(|b| b.on & screen != 0) {
                assert!(
                    page.contains(binding.does),
                    "{page}\nmisses {}",
                    binding.cap
                );
            }
        }
    }

    #[test]
    fn every_hint_a_screen_shows_is_a_binding_of_that_screen() {
        let panel = boxes(&[None]);
        let ask = Ask::alias("a3f9");
        let shown = [
            (view_of(&panel).hints, on::BOXES),
            (
                list_of(&Picker::new(NEW_HEADING, Vec::new())).hints,
                on::PICK,
            ),
            (list_of(&Form::new(None, None)).hints, on::FORM),
            (list_of(&ask).hints, on::ASK),
        ];
        for (hints, on) in shown {
            assert_eq!(hints, hints_for(on));
        }
        for (reader, on) in [
            (Reader::confirm("x"), on::CONFIRM),
            (Reader::message("x"), on::MESSAGE),
        ] {
            let View::Text { hints, .. } = reader.view() else {
                panic!("a list, not a text");
            };
            assert_eq!(hints, hints_for(on));
        }
    }

    /// The key that only ever answers a question has nothing to offer
    /// when nothing was asked.
    #[test]
    fn the_key_that_answers_a_question_is_named_on_the_question() {
        let mut asking = boxes(&[None]);
        asking.update(Press::Typed('x'), ROOMY);
        assert!(note_of(&asking).contains("y confirm"));
        assert_eq!(command(Press::Typed('y'), on::BOXES), Some(Key::Yes));
        assert_eq!(command(Press::Typed('y'), on::PICK), None);
        assert!(!hints_for(on::BOXES).iter().any(|hint| hint.cap == "y"));
    }

    #[test]
    fn a_character_the_panel_does_not_bind_decodes_to_nothing() {
        assert_eq!(command(Press::Typed('z'), on::BOXES), None);
        assert_eq!(command(Press::Typed('Y'), on::BOXES), None);
        assert_eq!(command(Press::Typed('W'), on::BOXES), None);
        assert_eq!(command(Press::Typed('w'), on::ROLES), None);
        assert_eq!(command(Press::Typed('n'), on::PICK), None);
    }

    #[test]
    fn a_refusal_is_cleared_by_the_next_key() {
        let mut panel = boxes(&[None, Some(7)]);
        panel.update(Press::Typed('d'), ROOMY);
        assert!(note_of(&panel).contains("not running"));
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(note_of(&panel), "");
    }

    fn typed(panel: &mut Panel, text: &str) {
        for c in text.chars() {
            panel.update(Press::Typed(c), ROOMY);
        }
    }

    /// Boxes with aliases, so a filter has something to match on.
    fn named(pids: &[Option<u32>], names: &[&str]) -> Panel {
        let mut panel = boxes(pids);
        for (entry, name) in panel.boxes.iter_mut().zip(names) {
            entry.record.alias = Some((*name).to_owned());
        }
        panel
    }

    #[test]
    fn a_filter_narrows_the_list_and_the_heading_says_to_what() {
        let mut panel = named(&[None, None, None], &["api", "web", "api-old"]);
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "api");
        panel.update(Press::Enter, ROOMY);

        let list = view_of(&panel);
        let said = text_of(&list);
        assert!(said.contains("api"), "{said}");
        assert!(!said.contains("web"), "{said}");
        assert_eq!(list.rows.len(), 2, "{said}");
        assert!(
            list.heading.contains("/api") && list.heading.contains("2 of 3"),
            "{}",
            list.heading
        );
    }

    #[test]
    fn a_filter_finds_a_box_by_a_workspace_the_table_has_no_cell_for() {
        let mut panel = boxes(&[None, None]);
        panel.boxes[1].record.earlier = vec![PathBuf::from("/w/earlier")];
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "EARLIER");
        assert_eq!(on_box(&panel), Some("000000000001"));
        assert_eq!(view_of(&panel).rows.len(), 1);
    }

    #[test]
    fn a_letter_typed_into_a_filter_is_not_the_key_it_spells() {
        let mut panel = named(&[None], &["qwerty"]);
        panel.update(Press::Typed('/'), ROOMY);
        for c in "qw".chars() {
            assert_eq!(panel.update(Press::Typed(c), ROOMY), Action::Redraw);
        }
        assert!(
            view_of(&panel).heading.ends_with("/qw_"),
            "{}",
            view_of(&panel).heading
        );
        panel.update(Press::Enter, ROOMY);
        assert_eq!(panel.update(Press::Typed('q'), ROOMY), Action::Quit);
    }

    #[test]
    fn a_filter_that_hides_the_cursor_moves_it_to_a_row_that_is_shown() {
        let mut panel = named(&[Some(7), None], &["web", "api"]);
        assert_eq!(on_box(&panel), Some("000000000000"));
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "api");
        assert_eq!(on_box(&panel), Some("000000000001"));
        panel.update(Press::Enter, ROOMY);
        assert_eq!(
            panel.update(Press::Enter, ROOMY),
            Action::Workspaces("000000000001".to_owned())
        );
    }

    #[test]
    fn a_filter_that_matches_nothing_says_so_and_not_that_there_are_none() {
        let mut panel = named(&[None], &["api"]);
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "zzz");
        let list = view_of(&panel);
        assert!(list.rows.is_empty());
        assert_eq!(list.empty, "no box matches zzz");
        assert_eq!(list.selected, None);
        assert_eq!(panel.update(Press::Escape, ROOMY), Action::Redraw);
        let list = view_of(&panel);
        assert_eq!(list.selected, Some(0));
        assert!(list.heading.contains("[boxes]"), "{}", list.heading);
    }

    #[test]
    fn escape_clears_a_filter_before_it_leaves() {
        let mut panel = named(&[None], &["api"]);
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "api");
        panel.update(Press::Enter, ROOMY);
        assert_eq!(panel.update(Press::Escape, ROOMY), Action::Redraw);
        assert!(!view_of(&panel).heading.contains("/api"));
        assert_eq!(panel.update(Press::Escape, ROOMY), Action::Quit);
    }

    #[test]
    fn backspace_takes_back_one_character_of_a_filter() {
        let mut panel = named(&[None, None], &["api", "web"]);
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "apx");
        assert_eq!(view_of(&panel).rows.len(), 0);
        panel.update(Press::Backspace, ROOMY);
        assert_eq!(view_of(&panel).rows.len(), 1);
    }

    #[test]
    fn g_and_pages_move_the_cursor_further_than_one_row() {
        let mut panel = boxes(&[None; 40]);
        let small = Seen { page: 10, last: 0 };
        panel.update(Press::Typed('G'), small);
        assert_eq!(on_box(&panel), Some("000000000027"));
        panel.update(Press::Typed('g'), small);
        assert_eq!(on_box(&panel), Some("000000000000"));
        panel.update(Press::PageDown, small);
        assert_eq!(on_box(&panel), Some("00000000000a"));
        panel.update(Press::PageUp, small);
        assert_eq!(on_box(&panel), Some("000000000000"));
        panel.update(Press::End, small);
        assert_eq!(on_box(&panel), Some("000000000027"));
        panel.update(Press::Home, small);
        assert_eq!(on_box(&panel), Some("000000000000"));
    }

    fn page_of<T>(step: Step<T>) -> Option<String> {
        match step {
            Step::Read(page) => Some(page),
            Step::Stay | Step::Done(_) => None,
        }
    }

    #[test]
    fn question_mark_shows_the_keys_page_of_the_screen_it_is_on() {
        let help = Press::Typed('?');
        let mut cases = vec![
            (
                "the picker",
                on::PICK,
                page_of(Picker::new(NEW_HEADING, items(&["workspace"])).update(help, ROOMY)),
            ),
            (
                "the form",
                on::FORM,
                page_of(Form::new(None, None).update(help, ROOMY)),
            ),
            (
                "a text to agree to",
                on::CONFIRM,
                page_of(Reader::confirm("a recipe").update(help, ROOMY)),
            ),
            (
                "a text to read",
                on::MESSAGE,
                page_of(Reader::message("a refusal").update(help, ROOMY)),
            ),
        ];
        for (case, tab, on) in [
            ("the boxes tab", Tab::Boxes, on::BOXES),
            ("the roles tab", Tab::Roles, on::ROLES),
            ("the store tab", Tab::Store, on::STORE),
            ("the secrets tab", Tab::Secrets, on::SECRETS),
            ("the host tab", Tab::Doctor, on::DOCTOR),
        ] {
            let mut panel = boxes(&[None]);
            panel.goto(tab);
            let page = match panel.update(help, ROOMY) {
                Action::Read(page) => Some(page),
                _ => None,
            };
            cases.push((case, on, page));
        }
        for (case, on, page) in cases {
            assert_eq!(page, Some(keys_page(on)), "{case}");
        }
    }

    /// A sheet of one-cell rows, keyed by that cell.
    fn sheet(names: &[&str]) -> Sheet {
        Sheet {
            columns: columns(["NAME"], [Fit::Fixed]),
            rows: names
                .iter()
                .map(|name| SheetRow {
                    key: (*name).to_owned(),
                    cells: vec![(*name).to_owned()],
                    tone: Tone::Plain,
                    detail: vec![Detail::said("about", *name)],
                })
                .collect(),
            empty: "nothing here".to_owned(),
            summary: Some("a summary".to_owned()),
        }
    }

    #[test]
    fn tab_moves_between_the_tabs_and_asks_for_the_rows_of_each() {
        let mut panel = boxes(&[None]);
        for expected in [
            Tab::Roles,
            Tab::Store,
            Tab::Secrets,
            Tab::Ssh,
            Tab::Doctor,
            Tab::Boxes,
        ] {
            assert_eq!(panel.update(Press::Tab, ROOMY), Action::Gather(expected));
            assert_eq!(panel.tab(), expected);
        }
        panel.update(Press::Tab, ROOMY);
        let heading = view_of(&panel).heading;
        assert!(heading.contains("[roles]"), "{heading}");
        assert!(heading.contains(" boxes "), "{heading}");
    }

    #[test]
    fn every_tab_keeps_its_own_cursor() {
        let mut panel = boxes(&[None, None]);
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(on_box(&panel), Some("000000000001"));

        panel.update(Press::Tab, ROOMY);
        panel.show(Tab::Roles, sheet(&["alphaca", "java"]));
        panel.update(Press::Typed('j'), ROOMY);
        let list = view_of(&panel);
        assert_eq!(list.rows[list.selected.expect("a cursor")].cells, ["java"]);

        for _ in 0..5 {
            panel.update(Press::Tab, ROOMY);
        }
        assert_eq!(panel.tab(), Tab::Boxes);
        assert_eq!(on_box(&panel), Some("000000000001"));
        panel.update(Press::Tab, ROOMY);
        assert_eq!(view_of(&panel).selected, Some(1));
    }

    #[test]
    fn a_sheet_that_loses_the_selected_row_keeps_the_cursor_in_its_place() {
        let mut panel = boxes(&[None]);
        panel.update(Press::Tab, ROOMY);
        panel.show(Tab::Roles, sheet(&["alphaca", "java", "rust"]));
        panel.update(Press::Typed('j'), ROOMY);
        panel.show(Tab::Roles, sheet(&["alphaca", "rust"]));
        let list = view_of(&panel);
        assert_eq!(list.rows[list.selected.expect("a cursor")].cells, ["rust"]);
    }

    #[test]
    fn a_key_does_what_the_tab_it_is_pressed_on_says() {
        let mut panel = boxes(&[None]);
        panel.update(Press::Tab, ROOMY);
        panel.show(Tab::Roles, sheet(&["alphaca"]));
        assert_eq!(panel.update(Press::Typed('a'), ROOMY), Action::Install);
        assert_eq!(
            panel.update(Press::Enter, ROOMY),
            Action::Show("alphaca".to_owned())
        );
        assert_eq!(panel.update(Press::Typed('x'), ROOMY), Action::Redraw);
        assert!(
            note_of(&panel).contains("uninstall role alphaca"),
            "{}",
            note_of(&panel)
        );
        assert_eq!(
            panel.update(Press::Typed('y'), ROOMY),
            Action::Do(Act::Uninstall("alphaca".to_owned()))
        );

        assert_eq!(panel.update(Press::Tab, ROOMY), Action::Gather(Tab::Store));
        panel.show(Tab::Store, sheet(&["/data/images/abc"]));
        assert_eq!(
            panel.update(Press::Typed('u'), ROOMY),
            Action::Gather(Tab::Store)
        );
        assert!(panel.widened());
        assert_eq!(panel.update(Press::Typed('x'), ROOMY), Action::Redraw);
        assert!(
            note_of(&panel).contains("everything no box here references"),
            "{}",
            note_of(&panel)
        );
        assert_eq!(
            panel.update(Press::Typed('y'), ROOMY),
            Action::Do(Act::Sweep(true))
        );

        panel.update(Press::Tab, ROOMY);
        panel.show(Tab::Secrets, sheet(&["GITHUB_TOKEN"]));
        assert_eq!(panel.update(Press::Typed('s'), ROOMY), Action::Keep);
        assert_eq!(panel.update(Press::Typed('x'), ROOMY), Action::Redraw);
        assert!(
            note_of(&panel).contains("forget GITHUB_TOKEN"),
            "{}",
            note_of(&panel)
        );
        assert_eq!(
            panel.update(Press::Typed('y'), ROOMY),
            Action::Do(Act::Forget("GITHUB_TOKEN".to_owned()))
        );

        assert_eq!(panel.update(Press::Tab, ROOMY), Action::Gather(Tab::Ssh));
        assert_eq!(panel.update(Press::Tab, ROOMY), Action::Gather(Tab::Doctor));
        assert_eq!(
            panel.update(Press::Typed('r'), ROOMY),
            Action::Gather(Tab::Doctor)
        );
    }

    #[test]
    fn each_tab_hints_its_own_keys_and_no_others() {
        let mut panel = boxes(&[None]);
        assert!(text_of(&view_of(&panel)).contains("d stop"));
        panel.update(Press::Tab, ROOMY);
        let said = text_of(&view_of(&panel));
        assert!(said.contains("a install"), "{said}");
        assert!(!said.contains("d stop"), "{said}");
    }

    #[test]
    fn a_tabs_detail_follows_its_cursor_and_its_summary_is_shown() {
        let mut panel = boxes(&[None]);
        panel.update(Press::Tab, ROOMY);
        assert_eq!(view_of(&panel).rows.len(), 0);
        panel.show(Tab::Roles, sheet(&["alphaca", "java"]));
        let list = view_of(&panel);
        assert_eq!(list.detail, [Detail::said("about", "alphaca")]);
        assert_eq!(list.summary.as_deref(), Some("a summary"));
        panel.update(Press::Typed('j'), ROOMY);
        assert_eq!(view_of(&panel).detail, [Detail::said("about", "java")]);
        panel.show(Tab::Roles, sheet(&[]));
        assert_eq!(view_of(&panel).empty, "nothing here");
    }

    #[test]
    fn moving_to_another_tab_clears_the_filter() {
        let mut panel = named(&[None, None], &["api", "web"]);
        panel.update(Press::Typed('/'), ROOMY);
        typed(&mut panel, "api");
        panel.update(Press::Enter, ROOMY);
        assert_eq!(view_of(&panel).rows.len(), 1);
        panel.update(Press::Tab, ROOMY);
        panel.show(Tab::Roles, sheet(&["alphaca", "java"]));
        assert_eq!(view_of(&panel).rows.len(), 2);
        for _ in 0..5 {
            panel.update(Press::Tab, ROOMY);
        }
        assert_eq!(view_of(&panel).rows.len(), 2);
    }

    #[test]
    fn the_store_and_host_tabs_show_what_their_commands_report() {
        let scanned = crate::gc::Store {
            items: vec![crate::gc::Item {
                path: PathBuf::from("/data/images/abc"),
                bytes: 2_000_000,
                verdict: crate::gc::Verdict::Unreferenced("no box names it".to_owned()),
                guard: None,
            }],
            shared: 3_000_000,
        };
        let sweep = crate::gc::Sweep::default();
        let store = store_sheet(&scanned, sweep);
        assert_eq!(store.rows[0].key, "/data/images/abc");
        assert_eq!(store.rows[0].cells, scanned.items[0].cells());
        let report = crate::gc::report(&scanned, sweep, &crate::gc::plan(&scanned, sweep));
        let summary = store.summary.expect("a total");
        let total = summary.split("   ").next().expect("the total");
        assert!(report.contains(total), "{report}\nmisses {total}");
        assert!(summary.contains("u takes"), "{summary}");

        let verdict = crate::doctor::evaluate(vec![crate::doctor::ProbeResult {
            probe: crate::doctor::Probe::UserNamespaces,
            outcome: crate::doctor::Outcome::Fail("blocked".to_owned()),
        }]);
        let host = doctor_sheet(&verdict);
        assert_eq!(host.rows[0].cells[1], "FAIL");
        assert_eq!(host.rows[0].tone, Tone::Bad);
        assert!(
            host.rows[0]
                .detail
                .contains(&Detail::said("detail", "blocked"))
        );
        let printed = verdict.to_string();
        assert!(printed.contains(&host.rows[0].cells[1]), "{printed}");
        assert!(
            printed.contains(&host.summary.expect("a verdict")),
            "{printed}"
        );
    }

    #[test]
    fn only_a_role_that_cannot_start_is_toned_as_broken() {
        let role = |state: &str| RoleRow {
            name: "java".to_owned(),
            from: "/roles/java".to_owned(),
            state: state.to_owned(),
        };
        let ready = crate::source::Missing::Nothing.state();
        let unfetched = crate::source::Missing::Checkout.state();
        let sheet = roles_sheet(&[role(ready), role(unfetched)], "/config/roles");
        assert_eq!(sheet.rows[0].tone, Tone::Plain);
        assert_eq!(sheet.rows[1].tone, Tone::Bad);
    }

    fn press_all(form: &mut Form, keys: &[Press]) {
        for key in keys {
            form.update(*key, ROOMY);
        }
    }

    fn type_in(form: &mut Form, text: &str) {
        for c in text.chars() {
            form.update(Press::Typed(c), ROOMY);
        }
        form.update(Press::Enter, ROOMY);
    }

    /// What the form shows is parsed back by the parser `wormhole box`
    /// uses, so a screen cannot promise an argument a start would refuse.
    #[test]
    fn what_the_form_shows_is_what_a_start_is_given() {
        let mut form = Form::new(Some("alphaca"), Some("grok"));
        press_all(
            &mut form,
            &[Press::Typed('j'), Press::Typed('j'), Press::Enter],
        );
        type_in(&mut form, "api");
        // The login steps through its answers.
        press_all(&mut form, &[Press::Typed('j'), Press::Enter, Press::Enter]);

        let argv = form.argv();
        assert_eq!(
            argv,
            [
                "--new",
                "--role",
                "alphaca",
                "--run",
                "grok",
                "--as",
                "api",
                "--credentials",
                "copy",
            ]
        );
        let list = list_of(&form);
        assert_eq!(
            list.rows.last().expect("the line").cells,
            ["start", form.command().as_str()]
        );

        let parsed = crate::run::parse_box_args(&argv).expect("a start would take this");
        assert!(parsed.new);
        assert_eq!(parsed.role.as_deref(), Some("alphaca"));
        assert_eq!(parsed.run.as_deref(), Some("grok"));
        assert_eq!(parsed.alias.as_deref(), Some("api"));
        assert_eq!(parsed.credentials, Some(crate::manifest::Credentials::Copy));

        form.update(Press::Typed('G'), ROOMY);
        assert_eq!(form.update(Press::Enter, ROOMY), Step::Done(Some(argv)));
    }

    #[test]
    fn an_unset_field_says_what_leaving_it_unset_means() {
        let mut form = Form::new(None, None);
        let said = text_of(&list_of(&form));
        assert!(said.contains("this workspace's wormhole.toml"), "{said}");
        assert!(said.contains("nothing; the agent runs"), "{said}");
        assert_eq!(form.argv(), ["--new"]);
        assert_eq!(form.update(Press::Typed('q'), ROOMY), Step::Done(None));
    }

    /// The form with `typed` given as the command that replaces the agent.
    fn form_running(typed: &str) -> Form {
        let mut form = Form::new(None, None);
        press_all(
            &mut form,
            &[Press::Typed('G'), Press::Typed('k'), Press::Enter],
        );
        type_in(&mut form, typed);
        form
    }

    #[test]
    fn a_quoted_command_in_the_form_is_one_argument() {
        let form = form_running("sh -c \"ls -la\"");
        assert_eq!(form.argv(), ["--new", "--", "sh", "-c", "ls -la"]);
        assert_eq!(form.command(), "wormhole box --new -- sh -c 'ls -la'");
        let parsed = crate::run::parse_box_args(&form.argv()).expect("a start would take this");
        assert_eq!(parsed.command, Some(items(&["sh", "-c", "ls -la"])));
    }

    #[test]
    fn a_quote_never_closed_is_refused_where_it_is_typed() {
        let form = form_running("sh -c 'ls");
        assert_eq!(form.argv(), ["--new"]);
        let list = list_of(&form);
        assert!(list.heading.contains("quotes group"), "{}", list.heading);
        assert_eq!(list.rows[0].cells, ["sh -c 'ls_"]);
        let note = list.note.expect("a refusal");
        assert!(note.text.contains("never closed"), "{note:?}");
        assert_eq!(note.level, Level::Refusal);
    }

    #[test]
    fn a_command_line_splits_as_a_shell_would_split_it() {
        for (line, expected) in [
            ("sh -c ls", vec!["sh", "-c", "ls"]),
            ("  sh   -c  ", vec!["sh", "-c"]),
            ("sh -c 'ls -la'", vec!["sh", "-c", "ls -la"]),
            ("sh -c \"echo 'hi'\"", vec!["sh", "-c", "echo 'hi'"]),
            ("echo \"a \\\"b\\\" c\"", vec!["echo", "a \"b\" c"]),
            ("echo a\\ b", vec!["echo", "a b"]),
            ("echo ''", vec!["echo", ""]),
            ("echo 'it'\\''s'", vec!["echo", "it's"]),
            ("echo $HOME *", vec!["echo", "$HOME", "*"]),
            ("", vec![]),
        ] {
            assert_eq!(words(line), Ok(items(&expected)), "{line}");
        }
        for open in ["sh -c 'ls", "sh -c \"ls", "echo \\"] {
            assert!(words(open).is_err(), "{open}");
        }
    }

    #[test]
    fn the_line_the_form_shows_splits_back_into_what_a_start_is_given() {
        let mut form = form_running("sh -c 'echo \"it'\\''s\" $HOME'");
        press_all(
            &mut form,
            &[
                Press::Typed('g'),
                Press::Typed('j'),
                Press::Typed('j'),
                Press::Enter,
            ],
        );
        type_in(&mut form, "my box");

        let argv = form.argv();
        assert_eq!(
            argv,
            [
                "--new",
                "--as",
                "my box",
                "--",
                "sh",
                "-c",
                "echo \"it's\" $HOME"
            ]
        );
        let line = form.command();
        let shown = line.strip_prefix("wormhole box ").expect("the command");
        assert_eq!(words(shown), Ok(argv));
    }

    #[test]
    fn a_question_takes_what_is_typed_and_never_draws_a_secret() {
        let mut ask = Ask::secret_value("GITHUB_TOKEN");
        assert_eq!(ask.update(Press::Enter, ROOMY), Step::Stay);
        for c in "hunter2x".chars() {
            assert_eq!(ask.update(Press::Typed(c), ROOMY), Step::Stay);
        }
        ask.update(Press::Backspace, ROOMY);
        let list = list_of(&ask);
        assert_eq!(list.heading, "GITHUB_TOKEN, kept for every box:");
        assert_eq!(list.rows[0].cells, ["*******_"]);
        assert_eq!(
            ask.update(Press::Enter, ROOMY),
            Step::Done(Some("hunter2".to_owned()))
        );
        assert_eq!(ask.update(Press::Escape, ROOMY), Step::Done(None));
    }

    #[test]
    fn a_refused_answer_stays_to_be_changed_and_the_reason_goes_with_the_next_key() {
        let mut ask = Ask::alias("a3f9");
        ask.update(Press::Typed('q'), ROOMY);
        ask.refuse("a name may not be q");
        let list = list_of(&ask);
        assert_eq!(list.rows[0].cells, ["q_"]);
        assert_eq!(
            list.note.map(|note| note.text).as_deref(),
            Some("a name may not be q")
        );
        ask.update(Press::Typed('a'), ROOMY);
        assert_eq!(list_of(&ask).note, None);
    }

    /// The text of a reader and the line it is scrolled to.
    fn at(reader: &Reader) -> usize {
        match reader.view() {
            View::Text { at, .. } => at,
            View::List(_) => panic!("a list, not a text"),
        }
    }

    #[test]
    fn a_text_scrolls_to_its_last_line_and_no_further() {
        let seen = Seen { page: 8, last: 20 };
        let mut reader = Reader::confirm("a long text");
        assert_eq!(reader.update(Press::Typed('k'), seen), Step::Stay);
        assert_eq!(at(&reader), 0);
        reader.update(Press::PageDown, seen);
        assert_eq!(at(&reader), 8);
        for _ in 0..30 {
            reader.update(Press::Typed('j'), seen);
        }
        assert_eq!(at(&reader), 20);
        reader.update(Press::Typed('g'), seen);
        reader.update(Press::Typed('G'), seen);
        assert_eq!(at(&reader), 20);
        // A terminal grown since: the end is nearer, and up moves from it.
        reader.update(Press::Typed('k'), Seen { page: 8, last: 5 });
        assert_eq!(at(&reader), 4);
    }

    #[test]
    fn only_a_text_to_agree_to_takes_enter() {
        let mut agree = Reader::confirm("a recipe");
        assert_eq!(agree.update(Press::Enter, ROOMY), Step::Done(true));
        assert_eq!(agree.update(Press::Typed('q'), ROOMY), Step::Done(false));
        let mut read = Reader::message("a refusal");
        assert_eq!(read.update(Press::Enter, ROOMY), Step::Stay);
        assert_eq!(read.update(Press::Escape, ROOMY), Step::Done(false));
    }

    #[test]
    fn n_starts_a_new_box_with_or_without_a_selection() {
        assert_eq!(running(&[]).update(Press::Typed('n'), ROOMY), Action::New);
        assert_eq!(running(&[1]).update(Press::Typed('n'), ROOMY), Action::New);
    }

    #[test]
    fn the_panel_names_what_the_scan_could_not_read() {
        for (case, unreadable, lines, last) in [
            ("nothing unreadable", 0, 0, None),
            ("one home", 1, 2, Some("  home 0")),
            (
                "more than are shown",
                PROBLEMS_SHOWN + 3,
                PROBLEMS_SHOWN + 2,
                Some("  ... and 3 more"),
            ),
        ] {
            let mut panel = Panel::default();
            panel.refresh(Scan {
                problems: (0..unreadable).map(|n| format!("home {n}")).collect(),
                ..scan(&[Some(10)])
            });
            let notices = view_of(&panel).notices;
            assert_eq!(notices.len(), lines, "{case}: {notices:?}");
            assert_eq!(
                notices.last().map(String::as_str),
                last,
                "{case}: {notices:?}"
            );
            assert!(
                notices
                    .first()
                    .is_none_or(|first| first == "could not read:"),
                "{case}: {notices:?}"
            );
        }
    }

    #[test]
    fn the_panel_marks_the_selected_row_and_shows_the_hints() {
        let mut panel = running(&[10, 20]);
        panel.update(Press::Typed('j'), ROOMY);
        let list = view_of(&panel);
        assert_eq!(list.columns[0].title, "ID");
        assert_eq!(list.selected, Some(1));
        assert_eq!(list.rows[0].tone, Tone::Good);
        assert!(text_of(&list).contains("enter join, or start"));
    }

    #[test]
    fn an_empty_panel_says_no_boxes_without_a_cursor() {
        let list = view_of(&running(&[]));
        assert_eq!(list.empty, "no boxes yet");
        assert_eq!(list.selected, None);
        assert!(list.rows.is_empty());
        assert!(list.detail.is_empty());
    }

    #[test]
    fn the_detail_names_every_workspace_the_selected_box_has_served() {
        let mut panel = boxes(&[None]);
        panel.boxes[0].record.workspace = PathBuf::from("/w/a");
        panel.boxes[0].record.earlier = vec![PathBuf::from("/w/b"), PathBuf::from("/w/gone")];
        let list = panel.view(0, &|path| path != Path::new("/w/gone"));
        let said = text_of(&list);
        assert!(said.contains("/w/a  (last used)"), "{said}");
        assert!(said.contains("/w/b"), "{said}");
        let gone = list
            .detail
            .iter()
            .find(|one| one.value == "/w/gone  (gone)")
            .unwrap_or_else(|| panic!("{said}"));
        assert_eq!((gone.tone, gone.keeps), (Tone::Bad, Keeps::End));
    }

    #[test]
    fn the_detail_follows_the_cursor() {
        let mut panel = boxes(&[Some(7), None]);
        assert!(text_of(&view_of(&panel)).contains("running (pid 7)"));
        panel.update(Press::Typed('j'), ROOMY);
        assert!(text_of(&view_of(&panel)).contains("idle"));
    }

    #[test]
    fn checklist_toggles_and_returns_selected_keys() {
        let mut list = Checklist::new(
            "SSH hosts",
            vec![
                CheckItem {
                    key: "github.com".to_owned(),
                    label: "github.com".to_owned(),
                    detail: "git@github.com".to_owned(),
                    checked: true,
                    tone: Tone::Good,
                },
                CheckItem {
                    key: "prod".to_owned(),
                    label: "prod".to_owned(),
                    detail: "deploy@185.114.48.232:2222".to_owned(),
                    checked: false,
                    tone: Tone::Dim,
                },
            ],
        );
        assert_eq!(list.update(Press::Typed('j'), ROOMY), Step::Stay);
        assert_eq!(list.update(Press::Typed(' '), ROOMY), Step::Stay);
        assert_eq!(
            list.update(Press::Enter, ROOMY),
            Step::Done(Some(vec!["github.com".to_owned(), "prod".to_owned()]))
        );
        assert_eq!(list.update(Press::Typed('q'), ROOMY), Step::Done(None));
    }

    #[test]
    fn ssh_tab_bindings_and_box_ssh_key() {
        let mut panel = boxes(&[Some(7)]);
        assert_eq!(
            panel.update(Press::Typed('s'), ROOMY),
            Action::BoxSsh(panel.boxes[0].record.id.clone())
        );
        assert_eq!(panel.goto(Tab::Ssh), Action::Gather(Tab::Ssh));
        panel.show(
            Tab::Ssh,
            ssh_sheet(&[SshRowInfo {
                alias: "prod".to_owned(),
                target: "deploy@185.114.48.232:2222".to_owned(),
                key: Some("/home/n/.ssh/id_ed25519".to_owned()),
                trusted: false,
                proxy: None,
                is_default: false,
                is_custom: true,
            }]),
        );
        assert_eq!(
            panel.update(Press::Typed('t'), ROOMY),
            Action::TrustSsh("prod".to_owned())
        );
        assert_eq!(
            panel.update(Press::Typed('d'), ROOMY),
            Action::Do(Act::ToggleSshDefault("prod".to_owned()))
        );
        assert_eq!(panel.update(Press::Typed('a'), ROOMY), Action::AddSsh);
    }
}
