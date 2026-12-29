//! The panel on a real pty: the only place a screen can be seen.
//!
//! What these read is [`crate::common::shown`] for the words and
//! [`crate::common::screens`] for where they are, not the raw stream: a drawn
//! screen writes only the cells that changed and moves the cursor over
//! the rest, so the bytes are not the words. What is asserted on the raw
//! bytes is the one property that is about the bytes: the panel holds the
//! terminal in raw mode, where a newline moves down without returning to
//! the left margin, so anything else writing there lands as a staircase
//! across the box list.

use std::path::Path;

use crate::common::{on_a_terminal, on_a_terminal_in_steps, on_a_terminal_of, screens, shown};

/// Everything the panel wrote to a pty before quitting, keystrokes and
/// all. `q` is sent only once the hints are on screen, which is proof the
/// panel is already in raw mode.
fn panel_output(data_home: &Path) -> String {
    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data_home);
    on_a_terminal(command, "quit", b"q")
}

/// A home with no box record in it, which is what a box start that died
/// before writing one leaves behind.
fn unreadable_home(data_home: &Path, name: &str) {
    std::fs::create_dir_all(data_home.join("wormhole/homes").join(name)).expect("home");
}

/// A store holding one kept box, and the workspace it ran in.
fn one_box(data: &Path) -> (String, std::path::PathBuf) {
    let workspace = data.join("proj");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let workspace = workspace.canonicalize().expect("canonical");
    let id = wormhole_core::paths::box_id(&workspace, 0);
    (id, workspace)
}

/// On a real terminal, because the keys, the question and the removal
/// have to line up: `x` asks, `y` answers, and only then is the home gone.
#[test]
fn x_then_y_removes_the_selected_box_from_the_panel() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    let home = crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // Three keys in one answer: ask, confirm, leave. The panel reads them
    // one at a time, which is what the sequence is here to prove.
    let seen = shown(&on_a_terminal(command, "remove", b"xyq"));

    assert!(seen.contains(&format!("remove box {id}")), "{seen:?}");
    assert!(seen.contains("removed"), "{seen:?}");
    assert!(!home.exists(), "the home survived the panel");
}

/// Enter on an idle box asks where to start it. The list it opens is the
/// places that box can actually be started, and the cursor is already on
/// the one a start with nobody choosing would have taken.
#[test]
fn an_idle_box_shows_where_it_ran_and_enter_offers_only_where_it_can_start() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    let mut record = crate::common::a_record(&workspace, &id, None);
    // One it can still go back to, one that has been deleted since.
    let other = crate::common::a_dir(data, "other");
    record.earlier = vec![other.clone(), data.join("deleted")];
    crate::common::keep_box(data, &record);

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // Enter opens the list, `q` backs out of it, `q` leaves the panel.
    let seen = shown(&on_a_terminal(command, "join, or start", b"\rqq"));
    let from = seen
        .find("start this box in:")
        .unwrap_or_else(|| panic!("enter opened no list: {seen:?}"));
    let (panel, picker) = seen.split_at(from);
    let picker = &picker[..picker
        .find("enter choose")
        .unwrap_or_else(|| panic!("the list has no hints: {picker:?}"))];

    assert!(
        panel.contains("workspaces"),
        "the detail has no workspaces: {panel:?}"
    );
    assert!(
        panel.contains(&format!("{} (last used)", workspace.display())),
        "the detail does not mark the one last used: {panel:?}"
    );
    assert!(
        panel.contains(&other.display().to_string()),
        "the detail misses an earlier one: {panel:?}"
    );
    assert!(
        panel.contains(&format!("{} (gone)", data.join("deleted").display())),
        "the detail does not mark the one that is gone: {panel:?}"
    );
    assert!(
        picker.contains(&workspace.display().to_string()),
        "the list misses the one last used: {picker:?}"
    );
    assert!(
        picker.contains(&other.display().to_string()),
        "the list misses an earlier one: {picker:?}"
    );
    assert!(
        !picker.contains("deleted"),
        "the list offers one that is gone: {picker:?}"
    );
    assert!(
        picker.contains(&format!("> {}", workspace.display())),
        "the cursor is not where a silent start would go: {picker:?}"
    );
}

/// A session runs on the terminal the panel gave back, and the panel is
/// drawn again when it ends. One that failed waits for a key first, so
/// what it printed is read before the panel covers it.
#[test]
fn a_session_that_ends_comes_back_to_the_panel() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // Enter opens the picker, Enter starts the box in its only folder. That
    // start fails at once: the folder has no manifest and the box names no
    // role. A key brings the panel back, `q` leaves it.
    let seen = shown(&on_a_terminal(command, "join, or start", b"\r\r\rq"));
    assert!(
        seen.contains(&format!("wormhole box --id {id}: exit status")),
        "{seen:?}"
    );
    assert!(seen.contains("any key for the panel"), "{seen:?}");
    // Drawn twice: before the session and after it.
    assert!(seen.matches("join, or start").count() >= 2, "{seen:?}");
}

#[test]
fn a_resize_redraws_the_panel_at_the_new_width() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    let resized = crate::common::resized(command, "quit", (40, 24), b"q");
    let (before, after) = (shown(&resized.before), shown(&resized.after));

    // Eighty columns has room for the manifest's name; forty does not,
    // and the column is dropped rather than squeezed.
    assert!(before.contains("architect"), "{before:?}");
    assert!(
        !after.is_empty(),
        "nothing was drawn after the resize: {before:?}"
    );
    assert!(after.contains(&id), "{after:?}");
    assert!(!after.contains("architect"), "{after:?}");
    // The panel also redraws on its own once a second; that must not be
    // what answered the resize.
    assert!(
        resized.redrawn_in < std::time::Duration::from_millis(500),
        "redrawn {:?} after the resize",
        resized.redrawn_in
    );
}

/// The panel is the only thing allowed to write to the terminal it holds.
#[test]
fn a_home_the_scan_cannot_read_is_drawn_on_the_panel_not_printed_over_it() {
    let temp = tempfile::tempdir().expect("temp dir");
    unreadable_home(temp.path(), "proj-0123456789ab");
    let raw = panel_output(temp.path());
    let seen = shown(&raw);

    assert!(seen.contains("could not read:"), "{seen:?}");
    assert!(
        seen.contains("proj-0123456789ab holds no box record"),
        "{seen:?}"
    );
    let bytes = raw.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        assert!(
            *byte != b'\n' || (at > 0 && bytes[at - 1] == b'\r'),
            "a newline with no carriage return at byte {at}: {seen:?}"
        );
    }
}

#[test]
fn question_mark_puts_every_key_of_the_screen_on_a_screen() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // `?` opens the keys, `q` closes them, `q` leaves.
    let seen = shown(&on_a_terminal(command, "quit", b"?qq"));

    assert!(seen.contains("keys on this screen"), "{seen:?}");
    // Including the ones the hint line has no room to name.
    for expected in ["a screen down", "first", "rename"] {
        assert!(seen.contains(expected), "{seen:?} misses {expected}");
    }
}

#[test]
fn tab_reaches_the_rest_of_the_tool() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    command.env("XDG_CONFIG_HOME", data.join("config"));
    // Round every tab to the host, waiting for each to finish loading,
    // then leave.
    let seen = shown(&crate::common::on_a_terminal_of_in_steps(
        command,
        (80, 24),
        &[
            ("join, or start", b"\t"),
            ("no roles installed", b"\t"),
            ("WHAT SIZE PATH", b"\t"),
            ("no secrets kept", b"\t"),
            ("~/.ssh/config", b"\t"),
            ("PROBE RESULT", b"q"),
        ],
    ));

    // Each tab by what only it says. Not by the tab bar: only the cells
    // that changed are redrawn, so the bar arrives in pieces.
    assert!(seen.contains("no roles installed"), "{seen:?}");
    assert!(seen.contains("WHAT SIZE PATH"), "{seen:?}");
    assert!(seen.contains("no secrets kept"), "{seen:?}");
    assert!(seen.contains("SSH hosts found"), "{seen:?}");
    assert!(seen.contains("PROBE RESULT"), "{seen:?}");
}

#[test]
fn the_palette_shows_the_lines_it_runs_and_a_removal_from_it_still_asks() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    let home = crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // Open, filter to the one entry, end the typing, choose it, then
    // answer the question with anything but `y`, and leave.
    let seen = shown(&on_a_terminal(command, "quit", b":/take this box\r\rnq"));

    assert!(
        seen.contains("every command"),
        "no palette was drawn: {seen:?}"
    );
    for line in ["wormhole gc --delete", &format!("wormhole remove {id}")] {
        assert!(seen.contains(line), "the palette misses {line:?}: {seen:?}");
    }
    assert!(
        seen.contains(&format!("remove box {id}?")),
        "the removal did not ask: {seen:?}"
    );
    assert!(home.exists(), "the palette removed a box without asking");
}

#[test]
fn a_control_chord_is_never_the_letter_under_it() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    // Ctrl-D, Ctrl-X, a filter left with Ctrl-C, then a real `q`.
    let seen = shown(&on_a_terminal(command, "quit", b"\x04\x18/zz\x03q"));

    assert!(
        !seen.contains("not running"),
        "Ctrl-D stopped a box: {seen:?}"
    );
    assert!(
        !seen.contains("remove box"),
        "Ctrl-X asked to remove: {seen:?}"
    );
    assert!(
        !seen.contains("zzq"),
        "Ctrl-C typed into the filter instead of leaving it: {seen:?}"
    );
}

#[test]
fn n_with_nothing_to_start_from_says_so_and_stays_on_the_panel() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data).current_dir(&workspace);
    // `n` finds nothing to start from, `q` closes what says so, `q` leaves.
    let seen = shown(&on_a_terminal(command, "quit", b"nqq"));

    assert!(
        seen.contains("no wormhole.toml in this workspace and no roles in"),
        "{seen:?}"
    );
    assert!(seen.matches("join, or start").count() >= 2, "{seen:?}");
}

#[test]
fn a_panel_that_cannot_draw_gives_the_terminal_back() {
    use nix::sys::termios::{LocalFlags, tcgetattr};
    use std::process::Stdio;

    let temp = tempfile::tempdir().expect("temp dir");
    let pty = nix::pty::openpty(Some(&crate::common::TERMINAL), None).expect("a pty");
    // Raw mode is set on stdin; the screen is written to stdout, which
    // refuses every byte.
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full");
    let status = crate::common::binary()
        .env("XDG_DATA_HOME", temp.path())
        .env("TERM", "xterm")
        .stdin(Stdio::from(pty.slave.try_clone().expect("slave fd")))
        .stdout(Stdio::from(full))
        .stderr(Stdio::null())
        .status()
        .expect("wormhole binary should run");

    assert!(!status.success(), "drew on a full device: {status}");
    let modes = tcgetattr(&pty.slave).expect("terminal modes");
    assert!(
        modes
            .local_flags
            .contains(LocalFlags::ICANON | LocalFlags::ECHO),
        "the terminal was left in raw mode: {:?}",
        modes.local_flags
    );
}

/// A workspace whose recipe builds its image with these commands.
fn a_workspace_building(data: &Path, build: &[&str]) -> std::path::PathBuf {
    let workspace = crate::common::a_dir(data, "proj");
    let lines: Vec<String> = build.iter().map(|line| format!("{line:?}")).collect();
    std::fs::write(
        workspace.join("wormhole.toml"),
        format!(
            "version = 1\n[agent]\nrun = \"claude\"\n\
             [image]\nbase = \"file:///nothing/base.tar.gz\"\n\
             base_sha256 = \"{}\"\nbuild = [{}]\n",
            "0".repeat(64),
            lines.join(", ")
        ),
    )
    .expect("manifest");
    workspace
}

/// The permission preview of a new box in `workspace`, as a terminal of
/// `size` shows it once `keys` have been pressed on it.
fn preview_on(data: &Path, workspace: &Path, size: (u16, u16), keys: &str) -> Vec<String> {
    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data).current_dir(workspace);
    // `n`, the only recipe, the last line of the form, then the preview:
    // the keys, and `q` back out of each screen.
    let answer = format!("n\rG\r{keys}qqq");
    let drawn = screens(&on_a_terminal_of(
        command,
        size,
        "[boxes]",
        answer.as_bytes(),
    ));
    // The panel, the recipe list, the form, and then the preview.
    drawn
        .get(3)
        .unwrap_or_else(|| panic!("no preview was drawn: {drawn:#?}"))
        .clone()
}

/// A command from the palette runs on the terminal, as typed: a question
/// it asks is seen and answered there, and the panel waits until its
/// words are read.
#[test]
fn a_build_from_the_palette_asks_on_the_terminal() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let workspace = a_workspace_building(data, &["true"]);

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data).current_dir(&workspace);
    let seen = shown(&crate::common::on_a_terminal_in_steps(
        command,
        &[
            // Open, filter to the one entry, end the typing, choose it.
            ("quit", b":/build this recipe\r\r"),
            ("built from: file:///nothing/base.tar.gz", b"q"),
            ("any key for the panel", b" "),
            ("quit", b"q"),
        ],
    ));

    assert!(seen.contains("not approved"), "{seen:?}");
}

#[test]
fn the_last_line_of_a_preview_is_reachable_on_a_narrow_terminal() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let workspace = a_workspace_building(data, &["sh /tmp/first", "sh /tmp/the-last-step"]);

    let preview = preview_on(data, &workspace, (40, 12), "G");

    // Indented as the recipe has it: that is what says which line
    // belongs under which.
    assert!(
        preview
            .iter()
            .any(|line| line == "    sh /tmp/the-last-step"),
        "{preview:#?}"
    );
    // On two lines at this width, and both are there.
    let hints = preview.join(" ");
    for key in ["scroll up", "scroll down", "start", "back", "keys"] {
        assert!(hints.contains(key), "{key} is not on {preview:#?}");
    }
}

#[test]
fn a_token_wider_than_the_terminal_is_wrapped_not_cut() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let url = format!("https://example.test/{}/install.sh", "segment/".repeat(12));
    let workspace = a_workspace_building(data, &[&format!("wget {url}")]);

    let preview = preview_on(data, &workspace, (40, 60), "");

    let read: String = preview.iter().map(|line| line.trim()).collect();
    assert!(read.contains(&url), "{preview:#?}");
    assert!(preview.iter().all(|line| line.chars().count() <= 40));
}

#[test]
fn a_long_path_on_the_store_tab_is_cut_at_its_head_and_keeps_its_columns() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = crate::common::a_dir(
        temp.path(),
        "a-data-home-with-a-name-long-enough-to-crowd-a-row",
    );
    let (id, workspace) = one_box(&data);
    let record = crate::common::a_record(&workspace, &id, None);
    crate::common::keep_box(&data, &record);

    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", &data);
    let drawn = screens(&crate::common::on_a_terminal_of_in_steps(
        command,
        (60, 24),
        &[
            ("[boxes]", b"\t"),
            ("no roles installed", b"\t"),
            ("WHAT", b"q"),
        ],
    ));
    let store = drawn.last().expect("the store tab");

    let titles = store
        .iter()
        .find(|line| line.contains("WHAT"))
        .unwrap_or_else(|| panic!("{store:#?}"));
    assert!(
        titles.contains("SIZE") && titles.contains("PATH"),
        "{store:#?}"
    );
    assert!(
        store
            .iter()
            .any(|line| line.contains('\u{2026}') && line.ends_with(&record.key)),
        "{store:#?}"
    );
}

#[test]
fn the_tab_bar_and_the_empty_text_are_cut_to_a_narrow_terminal() {
    let temp = tempfile::tempdir().expect("temp dir");
    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", temp.path());
    let drawn = screens(&on_a_terminal_of(command, (30, 24), "[boxes]", b"\tq"));
    let roles = drawn.last().expect("the roles tab");

    let cut = |line: &String| line.chars().count() == 30 && line.ends_with('\u{2026}');
    assert!(roles[0].contains("[roles]") && cut(&roles[0]), "{roles:#?}");
    assert!(
        roles
            .iter()
            .any(|line| line.starts_with("no roles installed") && cut(line)),
        "{roles:#?}"
    );
}

/// A config home whose secret store holds `text`.
fn a_secret_store(config: &Path, text: &str) -> std::path::PathBuf {
    let dir = config.join("wormhole");
    std::fs::create_dir_all(&dir).expect("config home");
    std::fs::write(dir.join("secrets.toml"), text).expect("secret store");
    dir
}

/// The last screen of the panel run on `config` with `keys` pressed on it.
fn secrets_panel(temp: &Path, config: &Path, keys: &[u8]) -> Vec<String> {
    let mut command = crate::common::binary();
    command
        .env("XDG_DATA_HOME", temp.join("data"))
        .env("XDG_CONFIG_HOME", config);
    let drawn = screens(&on_a_terminal(command, "quit", keys));
    drawn.last().expect("the panel").clone()
}

#[test]
fn a_secret_store_that_cannot_be_read_is_said_on_the_panel() {
    let temp = tempfile::tempdir().expect("temp dir");
    let config = temp.path().join("config");
    a_secret_store(&config, "NAME = 5\n");

    // Three tabs to the secrets, `s` with a name and a value, then leave.
    let panel = secrets_panel(temp.path(), &config, b"\t\t\tsNAME\rvalue\rq");

    let said: Vec<&String> = panel
        .iter()
        .filter(|line| line.starts_with("the secret store is not valid"))
        .collect();
    assert_eq!(said.len(), 2, "the tab and the answer to `s`: {panel:#?}");
}

#[test]
fn a_secret_that_cannot_be_forgotten_is_said_on_the_panel() {
    use std::os::unix::fs::PermissionsExt as _;
    if nix::unistd::geteuid().is_root() {
        // Root writes where the mode says nobody may.
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let config = temp.path().join("config");
    let dir = a_secret_store(&config, "GITHUB_TOKEN = \"t\"\n");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("read-only");

    // Three tabs to the secrets, `x` and its `y`, then leave.
    let panel = secrets_panel(temp.path(), &config, b"\t\t\txyq");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("writable");

    assert!(
        panel.iter().any(|line| line.starts_with("cannot write")),
        "{panel:#?}"
    );
    assert!(
        panel.iter().any(|line| line.contains("GITHUB_TOKEN")),
        "{panel:#?}"
    );
}

/// The last screen the panel drew for `data` on a terminal of `size`,
/// once `keys` were pressed on it.
fn panel_at(data: &Path, size: (u16, u16), keys: &[u8]) -> Vec<String> {
    let mut command = crate::common::binary();
    command.env("XDG_DATA_HOME", data);
    let drawn = screens(&on_a_terminal_of(command, size, "[boxes]", keys));
    drawn.last().expect("the panel").clone()
}

#[test]
fn a_list_longer_than_the_terminal_shows_the_row_the_cursor_is_on() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let mut oldest = String::new();
    for n in 0..12u64 {
        let workspace = crate::common::a_dir(data, &format!("proj-{n}"));
        let id = wormhole_core::paths::box_id(&workspace, 0);
        let mut record = crate::common::a_record(&workspace, &id, None);
        record.started_unix = 100 - n;
        crate::common::keep_box(data, &record);
        oldest = id;
    }

    let panel = panel_at(data, (80, 14), b"Gq");

    assert!(
        panel
            .iter()
            .any(|line| line.starts_with(&format!("> {oldest}"))),
        "{panel:#?}"
    );
    assert!(
        panel.iter().any(|line| line.ends_with("-12 of 12")),
        "{panel:#?}"
    );
}

#[test]
fn a_narrow_terminal_keeps_what_identifies_a_box_and_the_end_of_its_path() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let workspace = crate::common::a_dir(
        data,
        "a-workspace-with-a-name-too-long-for-a-narrow-terminal",
    );
    let id = wormhole_core::paths::box_id(&workspace, 0);
    crate::common::keep_box(data, &crate::common::a_record(&workspace, &id, None));

    let panel = panel_at(data, (46, 24), b"q");

    assert_eq!(
        panel[2].split_whitespace().collect::<Vec<_>>(),
        ["ID", "STATE", "WORKSPACE"]
    );
    let row = &panel[3];
    assert!(
        row.starts_with(&format!("> {id}  idle   \u{2026}")),
        "{panel:#?}"
    );
    assert!(row.ends_with("-for-a-narrow-terminal"), "{panel:#?}");
    assert_eq!(row.chars().count(), 46, "{panel:#?}");
}

#[test]
fn a_column_that_says_nothing_goes_before_one_that_does() {
    let temp = tempfile::tempdir().expect("temp dir");
    let data = temp.path();
    let (id, workspace) = one_box(data);
    let mut record = crate::common::a_record(&workspace, &id, None);
    record.role = Some("java".to_owned());
    crate::common::keep_box(data, &record);
    // Room for every column but one: the mark, six gaps, and the cells
    // of the id, the name, the state, the role, the product and the age.
    let width = 2 + 6 * 2 + 12 + 9 + 5 + 4 + 6 + 9 + workspace.display().to_string().len();

    let panel = panel_at(data, (u16::try_from(width).expect("a width"), 24), b"q");

    // No box here has an alias, so that column goes, though by its rank
    // it would be the last to.
    assert_eq!(
        panel[2].split_whitespace().collect::<Vec<_>>(),
        [
            "ID",
            "NAME",
            "STATE",
            "ROLE",
            "AGENT",
            "LAST",
            "USED",
            "WORKSPACE"
        ]
    );
}

#[test]
fn hints_too_wide_for_the_terminal_lose_their_words_and_keep_every_key() {
    let temp = tempfile::tempdir().expect("temp dir");

    let panel = panel_at(temp.path(), (30, 24), b"q");

    let hints: Vec<&str> = panel[22..]
        .iter()
        .flat_map(|line| line.split_whitespace())
        .collect();
    assert_eq!(
        hints,
        [
            "enter", "n", "s", "d", "N", "r", "x", "tab", "/", ":", "q", "?"
        ]
    );
}

#[test]
fn the_new_box_preview_shows_what_the_form_changed() {
    let sandbox = crate::common::sandbox::Sandbox::new();
    crate::common::sandbox::write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\n[access]\ncredentials = \"none\"\n",
    );
    // `n`, pick this workspace's manifest, change login none -> copy,
    // confirm the form, and read the preview.
    let seen = shown(&on_a_terminal_in_steps(
        sandbox.command(&[]),
        &[
            ("quit", b"n"),
            ("start a new box from:", b"\r"),
            ("start a box with:", b"jjj\r\rjjj\r"),
            ("credentials: copy", b"q"),
            ("start a new box from:", b"qq"),
        ],
    ));
    assert!(seen.contains("credentials: copy"), "{seen:?}");
    assert!(
        !seen.contains("credentials: none — /login in the box"),
        "{seen:?}"
    );
}
