//! The terminal side of the screens `wormhole_core::tui` decides: raw
//! mode, keys in, and where each part of a view lands. ratatui lays out;
//! written here is what it does not do: which columns go on a narrow
//! terminal, cutting a cell with a mark, packing the hints into lines.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{Stdout, stdout};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{HighlightSpacing, Paragraph, Row as Cells, Table, TableState, Wrap};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};
use wormhole_core::home::Scan;
use wormhole_core::table::display_width;
use wormhole_core::tui::{
    self, Act, Action, Ask, Column, Fit, Hint, Keeps, Level, ListView, Panel, Picker, Press,
    Reader, Row, Screen, Seen, Step, Tab, Tone, View,
};

/// What the user chose in the panel. The terminal is already restored
/// when this returns, so the caller can run the session on it and come
/// back.
pub enum Pick {
    /// Join this running box (`wormhole attach <id>`).
    Attach(String),
    /// Ask where to start this idle box, then start it there.
    Workspaces(String),
    /// Start another box in the current workspace.
    New,
    /// Run this command of the tool's own, then come back.
    Run(Vec<String>),
    Quit,
}

/// Everything the panel needs from the host it is running on. Every
/// method is I/O, which is why none of it is in `wormhole-core`.
pub trait Host {
    /// Every box this host keeps, and what the scan could not read.
    fn boxes(&mut self) -> Scan;
    /// The rows of a tab that is not the box list. `widened` is the store
    /// tab's view state.
    fn gather(&mut self, tab: Tab, widened: bool) -> tui::Sheet;
    /// Something done without leaving the screen, reported back.
    fn act(&mut self, what: &Act) -> Result<(), String>;
    /// The whole recipe a role would run, or why it cannot be read.
    fn recipe(&mut self, name: &str) -> Result<String, String>;
    /// Installs a role by the reference typed, or says why not.
    fn install(&mut self, reference: &str) -> Result<(), String>;
    /// Adds a custom SSH host (`[user@]host[:port]`) to host-side `ssh.toml`.
    fn add_ssh(&mut self, spec: &str) -> Result<(), String>;
    /// Scans `alias` and returns `(confirmation_text, raw_known_hosts_lines)`.
    fn scan_ssh(&mut self, alias: &str) -> Result<(String, String), String>;
    /// Writes previously scanned `known_hosts` lines after user confirmation.
    fn save_ssh_trust(&mut self, raw_lines: &str) -> Result<(), String>;
    /// Builds the per-box SSH checklist items for `id`.
    fn box_ssh_items(&mut self, id: &str) -> Result<Vec<tui::CheckItem>, String>;
    /// Returns which of `aliases` are not yet in `known_hosts`.
    fn untrusted_ssh(&mut self, aliases: &[String]) -> Vec<String>;
    /// Starts gathering a tab in the background, if this host can. `None`
    /// gathers it at once on the panel's thread.
    fn gather_async(&mut self, _tab: Tab, _widened: bool) -> Option<Receiver<tui::Sheet>> {
        None
    }
}

/// Gathers running in the background, one at a time per tab.
#[derive(Default)]
struct Jobs {
    pending: BTreeMap<Tab, Receiver<tui::Sheet>>,
}

impl Jobs {
    fn any(&self) -> bool {
        !self.pending.is_empty()
    }

    fn start(&mut self, panel: &mut Panel, host: &mut dyn Host, tab: Tab, widened: bool) {
        if tab == Tab::Boxes {
            panel.refresh(host.boxes());
            return;
        }
        if let Some(receiver) = host.gather_async(tab, widened) {
            panel.loading(tab);
            self.pending.insert(tab, receiver);
        } else {
            panel.show(tab, host.gather(tab, widened));
        }
    }

    fn collect(&mut self, panel: &mut Panel) {
        let mut done = Vec::new();
        for (tab, receiver) in &self.pending {
            match receiver.try_recv() {
                Ok(sheet) => done.push((*tab, Some(sheet))),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => done.push((*tab, None)),
            }
        }
        for (tab, sheet) in done {
            self.pending.remove(&tab);
            match sheet {
                Some(sheet) => panel.show(tab, sheet),
                None => panel.stop_loading(tab),
            }
        }
    }
}

pub fn run(panel: &mut Panel, host: &mut dyn Host) -> Result<Pick, String> {
    let mut raw = Raw::enter()?;
    let mut jobs = Jobs::default();
    panel.refresh(host.boxes());
    let mut last_scan = Instant::now();
    loop {
        jobs.collect(panel);
        let mut live = Live {
            panel: &mut *panel,
            host: &mut *host,
            jobs: &mut jobs,
            last_scan: &mut last_scan,
        };
        let action = drive(&mut raw, &mut live)?;
        jobs.collect(panel);
        if let Some(pick) = perform(&mut raw, panel, host, &mut jobs, action)? {
            return Ok(pick);
        }
    }
}

/// The panel as a screen: the box list is scanned again every second a
/// key does not come. Only the box list: walking the store or probing the
/// host that often would be its own defect.
struct Live<'a> {
    panel: &'a mut Panel,
    host: &'a mut dyn Host,
    jobs: &'a mut Jobs,
    last_scan: &'a mut Instant,
}

impl Screen for Live<'_> {
    type Done = Action;

    fn view(&self) -> View<'_> {
        let exists = |path: &Path| path.is_dir();
        View::List(self.panel.view(crate::now_unix(), &exists))
    }

    fn update(&mut self, press: Press, seen: Seen) -> Step<Action> {
        match self.panel.update(press, seen) {
            Action::Redraw => Step::Stay,
            action => Step::Done(action),
        }
    }

    fn idle(&mut self) {
        self.jobs.collect(self.panel);
        if self.last_scan.elapsed() >= Duration::from_secs(1) {
            self.panel.refresh(self.host.boxes());
            *self.last_scan = Instant::now();
        }
    }

    fn idle_after(&self) -> Duration {
        if self.jobs.any() {
            Duration::from_millis(25)
        } else {
            Duration::from_secs(1)
        }
    }
}

/// A tab's rows, read again: boxes at once, the rest in the background
/// where the host can.
fn gather(panel: &mut Panel, host: &mut dyn Host, jobs: &mut Jobs, tab: Tab) {
    jobs.start(panel, host, tab, panel.widened());
}

/// Does one thing the panel asked for, or says which way to leave. One
/// body for a key and a palette entry, so the two cannot differ.
fn perform(
    raw: &mut Raw,
    panel: &mut Panel,
    host: &mut dyn Host,
    jobs: &mut Jobs,
    action: Action,
) -> Result<Option<Pick>, String> {
    match action {
        Action::Redraw => {}
        Action::Attach(id) => return Ok(Some(Pick::Attach(id))),
        Action::Workspaces(id) => return Ok(Some(Pick::Workspaces(id))),
        Action::New => return Ok(Some(Pick::New)),
        Action::Run(argv) => return Ok(Some(Pick::Run(argv))),
        Action::Quit => return Ok(Some(Pick::Quit)),
        Action::Ask(what) => {
            let next = panel.put(what);
            return perform(raw, panel, host, jobs, next);
        }
        Action::Goto(tab) => {
            let next = panel.goto(tab);
            return perform(raw, panel, host, jobs, next);
        }
        Action::Do(what) => {
            let outcome = host.act(&what);
            panel.refresh(host.boxes());
            if panel.tab() != Tab::Boxes {
                gather(panel, host, jobs, panel.tab());
            }
            panel.acted(&what, outcome);
        }
        Action::Gather(tab) => gather(panel, host, jobs, tab),
        Action::Read(text) => read(raw, text)?,
        Action::Show(name) => read(raw, host.recipe(&name).unwrap_or_else(|why| why))?,
        Action::Install => {
            let mut asking = Ask::role();
            while let Some(reference) = drive(raw, &mut asking)? {
                match host.install(&reference) {
                    Err(why) => asking.refuse(why),
                    Ok(()) => {
                        gather(panel, host, jobs, Tab::Roles);
                        break;
                    }
                }
            }
        }
        Action::Keep => {
            let Some(name) = drive(raw, &mut Ask::secret())? else {
                return Ok(None);
            };
            if let Some(value) = drive(raw, &mut Ask::secret_value(&name))? {
                let what = Act::Keep(name, value);
                let outcome = host.act(&what);
                gather(panel, host, jobs, Tab::Secrets);
                panel.acted(&what, outcome);
            }
        }
        Action::Name(id) => {
            let mut asking = Ask::alias(&id);
            while let Some(name) = drive(raw, &mut asking)? {
                let what = Act::Rename(id.clone(), name);
                match host.act(&what) {
                    Err(why) => asking.refuse(why),
                    Ok(()) => {
                        panel.refresh(host.boxes());
                        panel.acted(&what, Ok(()));
                        break;
                    }
                }
            }
        }
        Action::AddSsh => {
            let mut asking = Ask::ssh_host();
            while let Some(spec) = drive(raw, &mut asking)? {
                match host.add_ssh(&spec) {
                    Err(why) => asking.refuse(why),
                    Ok(()) => {
                        gather(panel, host, jobs, Tab::Ssh);
                        break;
                    }
                }
            }
        }
        Action::TrustSsh(alias) => match trust_in_panel(raw, host, &alias)? {
            Ok(true) => gather(panel, host, jobs, Tab::Ssh),
            Ok(false) => {}
            Err(why) => read(raw, format!("cannot trust {alias}:\n\n{why}\n"))?,
        },
        Action::BoxSsh(id) => {
            let items = match host.box_ssh_items(&id) {
                Ok(items) => items,
                Err(why) => {
                    read(raw, format!("cannot load SSH hosts:\n\n{why}\n"))?;
                    return Ok(None);
                }
            };
            let heading = format!("SSH hosts for box {id}:");
            let Some(selected) = drive(raw, &mut tui::Checklist::new(heading, items))? else {
                return Ok(None);
            };
            for alias in host.untrusted_ssh(&selected) {
                match trust_in_panel(raw, host, &alias)? {
                    Ok(true) => {}
                    Ok(false) => return Ok(None),
                    Err(why) => {
                        read(raw, format!("cannot trust {alias}:\n\n{why}\n"))?;
                        return Ok(None);
                    }
                }
            }
            let what = Act::SetBoxSsh(id, selected);
            let outcome = host.act(&what);
            panel.refresh(host.boxes());
            if panel.tab() == Tab::Ssh {
                gather(panel, host, jobs, Tab::Ssh);
            }
            panel.acted(&what, outcome);
        }
        Action::Commands(entries) => {
            if let Some(at) = drive(raw, &mut Picker::commands(&entries))? {
                return perform(raw, panel, host, jobs, entries[at].action.clone());
            }
        }
    }
    Ok(None)
}

/// Runs one screen on this terminal until it is over.
pub fn show<S: Screen>(mut screen: S) -> Result<S::Done, String> {
    let mut raw = Raw::enter()?;
    drive(&mut raw, &mut screen)
}

/// Shows a list until the user picks an item or backs out.
pub fn choose_from(heading: &'static str, items: &[String]) -> Result<Option<usize>, String> {
    show(Picker::new(heading, items.to_vec()))
}

/// Shows a block of text until the user agrees to it or backs out.
pub fn confirm(text: &str) -> Result<bool, String> {
    show(Reader::confirm(text))
}

/// A line under whatever the terminal already shows, and a wait for any
/// key: for a session that ended badly, whose words the panel would
/// cover the moment it came back. No alternate screen, so nothing is
/// hidden. Errors on the way are said and swallowed: there is no better
/// place for them than this terminal.
pub fn pause(text: &str) {
    use std::io::Write as _;
    let mut out = stdout();
    let _ = writeln!(out, "{text}. any key for the panel");
    let _ = out.flush();
    if let Err(e) = terminal::enable_raw_mode() {
        eprintln!("cannot wait for a key: {e}");
        return;
    }
    while let Ok(None) = next_press() {}
    let _ = terminal::disable_raw_mode();
}

/// The one loop every screen runs in, on a terminal somebody else holds:
/// a screen opened over another never enters the alternate screen again,
/// which would flash the shell on the way in and out.
fn drive<S: Screen>(raw: &mut Raw, screen: &mut S) -> Result<S::Done, String> {
    loop {
        let seen = raw.draw(&screen.view())?;
        if !event::poll(screen.idle_after()).map_err(|e| format!("cannot poll keys: {e}"))? {
            screen.idle();
            continue;
        }
        // Anything that is not a press, a resize among them, is answered
        // by the draw at the top of the loop.
        let Some(press) = next_press()? else {
            continue;
        };
        match screen.update(press, seen) {
            Step::Stay => {}
            Step::Read(text) => read(raw, text)?,
            Step::Done(done) => return Ok(done),
        }
    }
}

fn trust_in_panel(
    raw: &mut Raw,
    host: &mut dyn Host,
    alias: &str,
) -> Result<Result<bool, String>, String> {
    let (prompt, raw_lines) = match host.scan_ssh(alias) {
        Ok(scanned) => scanned,
        Err(why) => return Ok(Err(why)),
    };
    if !drive(raw, &mut Reader::confirm(&prompt))? {
        return Ok(Ok(false));
    }
    match host.save_ssh_trust(&raw_lines) {
        Ok(()) => Ok(Ok(true)),
        Err(why) => Ok(Err(why)),
    }
}

/// A text with nothing to agree to, over whatever screen is up.
fn read(raw: &mut Raw, text: String) -> Result<(), String> {
    drive(raw, &mut Reader::message(text)).map(drop)
}

/// The next event when it is a press, reported and not interpreted: the
/// screen says whether a letter is a key or a character in a filter.
fn next_press() -> Result<Option<Press>, String> {
    let Event::Key(key) = event::read().map_err(|e| format!("cannot read keys: {e}"))? else {
        return Ok(None);
    };
    if key.kind == KeyEventKind::Release {
        return Ok(None);
    }
    // A chord is not the letter under it: Ctrl-D must not be `d`, which
    // stops a box. Ctrl-C leaves whatever is up, as escape does.
    let chord = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    Ok(Some(match key.code {
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Press::Escape,
        KeyCode::Char(_) if chord => return Ok(None),
        KeyCode::Up => Press::Up,
        KeyCode::Down => Press::Down,
        KeyCode::Home => Press::Home,
        KeyCode::End => Press::End,
        KeyCode::PageUp => Press::PageUp,
        KeyCode::PageDown => Press::PageDown,
        KeyCode::Enter => Press::Enter,
        KeyCode::Esc => Press::Escape,
        KeyCode::Backspace => Press::Backspace,
        KeyCode::Tab => Press::Tab,
        KeyCode::Char(typed) => Press::Typed(typed),
        _ => return Ok(None),
    }))
}

/// Raw mode, the alternate screen and the drawing surface.
struct Raw {
    terminal: Terminal<CrosstermBackend<Stdout>>,
    _restore: Restore,
}

/// Gives the terminal back when dropped, whatever else was reached.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(stdout(), cursor::Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

/// What a terminal that cannot say how big it is is drawn as. A pty
/// opened without a size reports zero by zero, and a surface of nothing
/// draws nothing.
const UNMEASURED: Rect = Rect::new(0, 0, 80, 24);

impl Raw {
    fn enter() -> Result<Self, String> {
        terminal::enable_raw_mode().map_err(|e| format!("cannot enter raw mode: {e}"))?;
        let restore = Restore;
        // The first poll sets up the resize signal: before any draw, so a
        // resize right after the first one is not lost.
        event::poll(Duration::ZERO).map_err(|e| format!("cannot poll keys: {e}"))?;
        execute!(stdout(), EnterAlternateScreen, cursor::Hide)
            .map_err(|e| format!("cannot enter the alternate screen: {e}"))?;
        let backend = CrosstermBackend::new(stdout());
        let measured = terminal::size().is_ok_and(|(width, height)| width > 0 && height > 0);
        let terminal = if measured {
            Terminal::new(backend)
        } else {
            // Fixed: a backend that cannot measure itself cannot be
            // resized against either.
            Terminal::with_options(
                backend,
                TerminalOptions {
                    viewport: Viewport::Fixed(UNMEASURED),
                },
            )
        }
        .map_err(|e| format!("cannot take the terminal: {e}"))?;
        Ok(Raw {
            terminal,
            _restore: restore,
        })
    }

    fn draw(&mut self, view: &View) -> Result<Seen, String> {
        let mut seen = Seen::default();
        self.terminal
            .draw(|frame| {
                seen = match view {
                    View::List(list) => draw_list(frame, list),
                    View::Text { text, at, hints } => draw_text(frame, text, *at, hints),
                }
            })
            .map_err(|e| format!("cannot draw: {e}"))?;
        Ok(seen)
    }
}

/// Whether this terminal is to be coloured at all: `NO_COLOR` is the
/// convention. Emphasis survives without colour, because every tone is
/// also said in words.
fn coloured() -> bool {
    static COLOURED: OnceLock<bool> = OnceLock::new();
    *COLOURED.get_or_init(|| std::env::var_os("NO_COLOR").is_none_or(|set| set.is_empty()))
}

fn tone(tone: Tone) -> Style {
    match (coloured(), tone) {
        (_, Tone::Plain) | (false, Tone::Good) => Style::new(),
        (true, Tone::Dim) => Style::new().fg(Color::DarkGray),
        (true, Tone::Good) => Style::new().fg(Color::Green),
        (true, Tone::Bad) => Style::new().fg(Color::Red),
        (false, Tone::Dim) => Style::new().add_modifier(Modifier::DIM),
        (false, Tone::Bad) => bold(),
    }
}

fn level(level: Level) -> Style {
    match level {
        Level::Info => tone(Tone::Good),
        Level::Refusal => tone(Tone::Bad),
        Level::Question => bold(),
        Level::Busy => tone(Tone::Dim),
    }
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// The cursor's mark, in a column of its own on every list.
const MARK: &str = "> ";

/// The space between two columns, and between two hints.
const GAP: usize = 2;

/// The mark a cut text carries where the rest of it was.
const CUT: char = '…';

/// How many lines of a list are kept for it before what is said under
/// it gets any: the list is what the screen is for.
const LIST_FLOOR: usize = 4;

/// Narrower than this, a column that was cut says nothing worth a column.
const FLEX_MIN: usize = 12;

/// How many lines the hints take before their words go and the keycaps
/// stay alone.
const HINT_LINES: usize = 2;

fn short(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// `area` with up to `lines` rows taken off its top: what was taken, then
/// what is left.
fn top(area: Rect, lines: usize) -> [Rect; 2] {
    Layout::vertical([Constraint::Length(short(lines)), Constraint::Min(0)]).areas(area)
}

/// The same off its bottom: what is left, then what was taken.
fn bottom(area: Rect, lines: usize) -> [Rect; 2] {
    Layout::vertical([Constraint::Min(0), Constraint::Length(short(lines))]).areas(area)
}

/// Draws a list. On a terminal too short for all of it the parts give
/// way in this order: the lines under the table, the table down to its
/// floor, the note, the heading, and the hints last.
fn draw_list(frame: &mut Frame, list: &ListView) -> Seen {
    let width = usize::from(frame.area().width);
    let hints = footer(&list.hints, None, width);
    let note = list.note.as_ref().map(|note| {
        Paragraph::new(note.text.as_str())
            .style(level(note.level))
            .wrap(Wrap { trim: true })
    });
    let note_lines = note
        .as_ref()
        .map_or(0, |note| note.line_count(short(width)));
    let [area, hint_area] = bottom(frame.area(), hints.len());
    let [heading_area, area] = top(area, 2);
    let [area, note_area] = bottom(area, note_lines);

    let columns = fit(&list.columns, &list.rows, width.saturating_sub(MARK.len()));
    let titled = columns.iter().any(|one| !one.column.title.is_empty());
    let table_lines = match list.rows.len() {
        0 => 1,
        some => some + usize::from(titled),
    };
    let under = under(list, width);
    let room = usize::from(area.height);
    let under_lines = under
        .len()
        .min(room.saturating_sub(table_lines.min(LIST_FLOOR)));
    let [table_area, area] = top(area, table_lines.min(room - under_lines));
    let [under_area, _] = top(area, under_lines);

    let heading = Paragraph::new(cut(&list.heading, width, Keeps::Start)).style(bold());
    frame.render_widget(heading, heading_area);
    let page = if list.rows.is_empty() {
        let nothing = Paragraph::new(cut(&list.empty, width, Keeps::Start));
        frame.render_widget(nothing.style(tone(Tone::Dim)), table_area);
        1
    } else {
        draw_table(frame, table_area, list, &columns)
    };
    frame.render_widget(Paragraph::new(under), under_area);
    if let Some(note) = note {
        frame.render_widget(note, note_area);
    }
    frame.render_widget(Paragraph::new(hints), hint_area);
    Seen { page, last: 0 }
}

/// Draws the rows around the cursor, and under them which rows those are
/// when not all are. Returns how many rows a page is.
fn draw_table(frame: &mut Frame, area: Rect, list: &ListView, columns: &[Fitted]) -> usize {
    let titles = columns.iter().map(|fitted| fitted.column.title.as_str());
    let titled = usize::from(titles.clone().any(|title| !title.is_empty()));
    let total = list.rows.len();
    let scrolled = total + titled > usize::from(area.height);
    let [area, place_area] = bottom(area, usize::from(scrolled));
    let shown = usize::from(area.height).saturating_sub(titled).min(total);
    // The cursor in the middle of the rows shown, wherever the list is
    // long enough for it to be.
    let middle = list.selected.unwrap_or(0).saturating_sub(shown / 2);
    let first = middle.min(total - shown);

    let rows = list.rows.iter().map(|row| {
        let cells = columns.iter().map(|fitted| {
            let cell = row.cells.get(fitted.at).map_or("", String::as_str);
            cut(cell, fitted.wide, fitted.column.fit.keeps())
        });
        Cells::new(cells).style(tone(row.tone))
    });
    let widths = columns
        .iter()
        .map(|fitted| Constraint::Length(short(fitted.wide)));
    let mut table = Table::new(rows, widths)
        .column_spacing(short(GAP))
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol(MARK)
        .highlight_spacing(HighlightSpacing::Always);
    if titled > 0 {
        table = table.header(Cells::new(titles).style(bold()));
    }
    let mut state = TableState::new()
        .with_selected(list.selected)
        .with_offset(first);
    frame.render_stateful_widget(table, area, &mut state);
    if scrolled && shown > 0 {
        let place = format!("{}-{} of {total}", first + 1, first + shown);
        frame.render_widget(Paragraph::new(place).style(tone(Tone::Dim)), place_area);
    }
    shown.saturating_sub(1).max(1)
}

/// What a list says under its table: the total, the row the cursor is
/// on, and what could not be read.
fn under(list: &ListView, width: usize) -> Vec<Line<'_>> {
    let names = list
        .detail
        .iter()
        .map(|one| display_width(one.name))
        .max()
        .unwrap_or(0)
        + GAP;
    let summary = list
        .summary
        .iter()
        .map(|said| Line::raw(cut(said, width, Keeps::Start)));
    let detail = list.detail.iter().map(|one| {
        let value = cut(&one.value, width.saturating_sub(names), one.keeps);
        Line::styled(format!("{:names$}{value}", one.name), tone(one.tone))
    });
    let notices = list
        .notices
        .iter()
        .map(|notice| Line::styled(cut(notice, width, Keeps::Start), tone(Tone::Bad)));
    summary.chain(detail).chain(notices).collect()
}

/// Draws a text from its line `at` on, wrapped where it is too wide: a
/// recipe is read in full before it is agreed to, so nothing is cut.
fn draw_text(frame: &mut Frame, text: &str, at: usize, hints: &[Hint]) -> Seen {
    let area = frame.area();
    let width = usize::from(area.width);
    let body = Paragraph::new(text).wrap(Wrap { trim: false });
    let total = body.line_count(area.width);
    let plain = footer(hints, None, width);
    let whole = total + plain.len() <= usize::from(area.height);
    let hint_lines = if whole {
        plain.len()
    } else {
        // Room for the widest the place in the text can read, so the
        // place drawn below never needs a line more.
        let widest = format!("{total}-{total} of {total}");
        footer(hints, Some(widest), width).len()
    };
    let [body_area, hint_area] = bottom(area, hint_lines);
    let room = usize::from(body_area.height);
    let last = total.saturating_sub(room);
    let first = at.min(last);
    let place = (!whole && room > 0).then(|| format!("{}-{} of {total}", first + 1, first + room));
    frame.render_widget(body.scroll((short(first), 0)), body_area);
    frame.render_widget(Paragraph::new(footer(hints, place, width)), hint_area);
    Seen {
        page: room.saturating_sub(1).max(1),
        last,
    }
}

/// A column a table shows: its place among all of them, and how wide it
/// is drawn.
struct Fitted<'a> {
    at: usize,
    column: &'a Column,
    wide: usize,
}

/// Which columns a table `width` wide shows, and how wide each is drawn.
///
/// Dropping, not squeezing every column: eight columns cut to four
/// characters each fit and say nothing.
fn fit<'a>(columns: &'a [Column], rows: &[Row], width: usize) -> Vec<Fitted<'a>> {
    let cells = |at: usize| rows.iter().filter_map(move |row| row.cells.get(at));
    let mut kept: Vec<Fitted> = columns
        .iter()
        .enumerate()
        .map(|(at, column)| {
            let widest = cells(at).map(|cell| display_width(cell)).max();
            let wide = widest.unwrap_or(0).max(display_width(&column.title));
            Fitted { at, column, wide }
        })
        .collect();
    let spread = |kept: &[Fitted]| {
        kept.iter().map(|one| one.wide).sum::<usize>() + GAP * kept.len().saturating_sub(1)
    };

    // A column of nothing but dashes goes before one that says something.
    let says = |at: usize| cells(at).any(|cell| !matches!(cell.as_str(), "" | "-"));
    let mut spare: Vec<(bool, u8, usize)> = kept
        .iter()
        .filter_map(|one| match one.column.fit {
            Fit::Drop(rank) => Some((says(one.at), rank, one.at)),
            Fit::Fixed | Fit::Flex(_) => None,
        })
        .collect();
    spare.sort_unstable();
    for (_, _, dropped) in spare {
        if spread(&kept) <= width {
            break;
        }
        kept.retain(|one| one.at != dropped);
    }

    let flex = kept
        .iter()
        .position(|one| matches!(one.column.fit, Fit::Flex(_)));
    if let Some(flex) = flex {
        let room = width.saturating_sub(spread(&kept) - kept[flex].wide);
        if room < kept[flex].wide.min(FLEX_MIN) && kept.len() > 1 {
            kept.remove(flex);
        } else {
            kept[flex].wide = kept[flex].wide.min(room);
        }
    }

    // A table of no columns says nothing at all, so one always stays.
    while kept.len() > 1 && spread(&kept) > width {
        kept.pop();
    }
    let others = kept.len().saturating_sub(1);
    let room = width.saturating_sub(spread(&kept[..others]) + GAP * others.min(1));
    if let Some(last) = kept.last_mut() {
        last.wide = last.wide.min(room);
    }
    kept
}

/// `text` in at most `width` columns, with a mark where the rest was.
///
/// By columns, not by characters: a CJK character takes two and a
/// combining mark none.
fn cut(text: &str, width: usize, keeps: Keeps) -> Cow<'_, str> {
    if display_width(text) <= width {
        return Cow::Borrowed(text);
    }
    let Some(room) = width.checked_sub(1) else {
        return Cow::Borrowed("");
    };
    let mut used = 0;
    let fits = |c: &char| {
        used += display_width(c.encode_utf8(&mut [0; 4]));
        used <= room
    };
    Cow::Owned(match keeps {
        Keeps::Start => text.chars().take_while(fits).chain([CUT]).collect(),
        Keeps::End => {
            let end: Vec<char> = text.chars().rev().take_while(fits).collect();
            std::iter::once(CUT).chain(end.into_iter().rev()).collect()
        }
    })
}

/// The hints, and after them where a reader is in a text, in lines no
/// wider than `width`.
///
/// Never a cut line: a keycap with no word beside it is still a key
/// somebody can press, and half a word is not. So where the words do not
/// fit in [`HINT_LINES`], the keycaps stand alone.
fn footer(hints: &[Hint], place: Option<String>, width: usize) -> Vec<Line<'static>> {
    let pieces = |words: bool| {
        let hints = hints.iter().map(move |hint| {
            let mut piece = vec![Span::styled(hint.cap, bold())];
            if words {
                piece.push(Span::raw(format!(" {}", hint.does)));
            }
            piece
        });
        let place = place
            .iter()
            .map(|place| vec![Span::styled(place.clone(), tone(Tone::Dim))]);
        hints.chain(place)
    };
    let whole = pack(pieces(true), width);
    if whole.len() <= HINT_LINES {
        return whole;
    }
    let mut caps = pack(pieces(false), width);
    caps.truncate(HINT_LINES);
    caps
}

/// `pieces` in lines, each piece whole and a gap from the one before it.
fn pack(pieces: impl Iterator<Item = Vec<Span<'static>>>, width: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = Vec::new();
    for piece in pieces {
        let wide: usize = piece.iter().map(Span::width).sum();
        match lines.last_mut() {
            Some(line) if line.width() + GAP + wide <= width => {
                line.push_span(Span::raw(" ".repeat(GAP)));
                line.extend(piece);
            }
            _ => lines.push(Line::from(piece)),
        }
    }
    lines
}
