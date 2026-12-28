//! What the tests that read this repository's own files need to find it,
//! and the one way they drive wormhole on a real terminal.

pub mod sandbox;

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The binary under test, with a config home that does not exist: no
/// test may read the developer's own roles and secrets, and one that
/// needs a config home names its own.
pub fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wormhole"));
    command.env("XDG_CONFIG_HOME", "/nonexistent/wormhole-test-config");
    command
}

pub fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/wormhole sits two levels under the repository root")
}

/// A screen that never appears must fail the test, not hold it. Without
/// this the read loop below blocks on a child that will never write again
/// and never exit, and the suite hangs instead of reporting.
const PATIENCE: Duration = Duration::from_secs(30);

/// Runs a command on a real pty, answers one prompt, and returns
/// everything it wrote, keystrokes and all.
///
/// Some of wormhole only exists on a terminal: the panel holds one in raw
/// mode, and the confirm that stands between a fetched role and this
/// machine is drawn on one. Both are driven the same way: wait for the
/// screen to say it is ready, then send the one key that answers it. So
/// there is one body for it rather than a copy per test.
pub fn on_a_terminal(command: Command, wait_for: &str, answer: &[u8]) -> String {
    on_a_terminal_of(command, TERMINAL_SIZE, wait_for, answer)
}

/// The same, on a terminal `(width, height)` in size from the start.
pub fn on_a_terminal_of(
    command: Command,
    size: (u16, u16),
    wait_for: &str,
    answer: &[u8],
) -> String {
    in_steps(command, size, &[(wait_for, answer)])
}

/// The same, answering each step once its words are drawn after the
/// answer before it: keys sent early would go to whoever reads first.
pub fn on_a_terminal_in_steps(command: Command, steps: &[(&str, &[u8])]) -> String {
    in_steps(command, TERMINAL_SIZE, steps)
}

/// The same, on a terminal of `size` from the start.
pub fn on_a_terminal_of_in_steps(
    command: Command,
    size: (u16, u16),
    steps: &[(&str, &[u8])],
) -> String {
    in_steps(command, size, steps)
}

fn in_steps(command: Command, size: (u16, u16), steps: &[(&str, &[u8])]) -> String {
    let driven = drive(command, size, steps, None);
    let seen = driven.before + &driven.after;
    assert!(driven.status.success(), "exited {}:\n{seen}", driven.status);
    seen
}

/// The same drive, for a question whose answer is a refusal.
pub fn on_a_refused_terminal(command: Command, wait_for: &str, answer: &[u8]) -> String {
    let (seen, status) = drive_terminal(command, wait_for, answer);
    assert!(
        !status.success(),
        "exited {status}, should have refused:\n{seen}"
    );
    seen
}

/// The words a terminal would be showing, from the bytes drawn on it.
///
/// A drawn screen is not a stream of lines: cells are written where they
/// changed and the cursor is moved over the ones that did not, so `x` and
/// `remove` arrive with an escape sequence between them and the space
/// between them is never written at all. Each escape becomes one space
/// and runs of blanks collapse, which turns the stream back into the
/// words on the screen — which is what a test about a screen should be
/// asserting on.
pub fn shown(drawn: &str) -> String {
    let mut said = String::new();
    let mut rest = drawn.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '\u{1b}' {
            said.push(c);
            continue;
        }
        said.push(' ');
        // CSI and OSC alike: parameter bytes, then one final byte.
        if rest.peek() == Some(&'[') || rest.peek() == Some(&']') {
            rest.next();
        }
        for byte in rest.by_ref() {
            if ('@'..='~').contains(&byte) {
                break;
            }
        }
    }
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every screen the stream drew, as the rows a terminal was showing each
/// time the program left the alternate screen. Where [`shown`] gives the
/// words, this gives the places: which row, which column, what was cut.
pub fn screens(drawn: &str) -> Vec<Vec<String>> {
    let mut grid: Vec<Vec<char>> = Vec::new();
    let (mut row, mut column) = (0usize, 0usize);
    let mut left = Vec::new();
    let mut rest = drawn.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\u{1b}' => {
                if rest.next_if_eq(&'[').is_none() {
                    continue;
                }
                let mut sequence = String::new();
                for byte in rest.by_ref() {
                    sequence.push(byte);
                    if ('@'..='~').contains(&byte) {
                        break;
                    }
                }
                match sequence.as_str() {
                    "?1049l" => left.push(rows_of(&std::mem::take(&mut grid))),
                    "?1049h" | "2J" => grid.clear(),
                    moved if moved.ends_with('H') => {
                        let mut at = moved[..moved.len() - 1]
                            .split(';')
                            .map(|n| n.parse::<usize>().unwrap_or(1).saturating_sub(1));
                        (row, column) = (at.next().unwrap_or(0), at.next().unwrap_or(0));
                    }
                    _ => {}
                }
            }
            '\r' => column = 0,
            '\n' => row += 1,
            c => {
                if grid.len() <= row {
                    grid.resize(row + 1, Vec::new());
                }
                if grid[row].len() <= column {
                    grid[row].resize(column + 1, ' ');
                }
                grid[row][column] = c;
                column += 1;
            }
        }
    }
    left
}

fn rows_of(grid: &[Vec<char>]) -> Vec<String> {
    grid.iter()
        .map(|row| row.iter().collect::<String>().trim_end().to_owned())
        .collect()
}

/// The size every test terminal has unless a test names its own.
///
/// Given rather than left unset: `openpty(None, ..)` makes a terminal that
/// reports zero by zero, which is a shape no real terminal has and which
/// hid the one thing these tests exist to drive: a panel drawn for a
/// surface it has measured.
pub const TERMINAL: nix::pty::Winsize = nix::pty::Winsize {
    ws_row: 24,
    ws_col: 80,
    ws_xpixel: 0,
    ws_ypixel: 0,
};

const TERMINAL_SIZE: (u16, u16) = (TERMINAL.ws_col, TERMINAL.ws_row);

fn winsize((width, height): (u16, u16)) -> nix::pty::Winsize {
    nix::pty::Winsize {
        ws_col: width,
        ws_row: height,
        ..TERMINAL
    }
}

nix::ioctl_write_ptr_bad!(set_terminal_size, nix::libc::TIOCSWINSZ, nix::pty::Winsize);
nix::ioctl_write_int_bad!(take_as_controlling_terminal, nix::libc::TIOCSCTTY);

/// What a screen drew before the terminal under it was resized, what it
/// drew after, and how long after the resize the first of that came.
pub struct Resized {
    pub before: String,
    pub after: String,
    pub redrawn_in: Duration,
}

/// Drives a screen, resizes the terminal under it, and answers once it
/// has drawn again.
///
/// The only way to prove a screen reacts to a resize: the kernel raises
/// `SIGWINCH` on the terminal's foreground group when the size is set,
/// which is where a redraw has to come from.
pub fn resized(command: Command, wait_for: &str, to: (u16, u16), answer: &[u8]) -> Resized {
    let driven = drive(command, TERMINAL_SIZE, &[(wait_for, answer)], Some(to));
    assert!(
        driven.status.success(),
        "exited {}:\n{}{}",
        driven.status,
        driven.before,
        driven.after
    );
    Resized {
        before: driven.before,
        after: driven.after,
        redrawn_in: driven.redrawn_in.expect("a resize was answered"),
    }
}

/// The pty loop both wrappers share. The caller judges the exit.
pub fn drive_terminal(
    command: Command,
    wait_for: &str,
    answer: &[u8],
) -> (String, std::process::ExitStatus) {
    let driven = drive(command, TERMINAL_SIZE, &[(wait_for, answer)], None);
    (driven.before + &driven.after, driven.status)
}

struct Driven {
    before: String,
    after: String,
    status: std::process::ExitStatus,
    redrawn_in: Option<Duration>,
}

/// `before` is what was drawn up to the first answer, `after` the rest.
fn drive(
    mut command: Command,
    size: (u16, u16),
    steps: &[(&str, &[u8])],
    resize: Option<(u16, u16)>,
) -> Driven {
    use std::os::unix::process::CommandExt as _;

    let pty = nix::pty::openpty(Some(&winsize(size)), None).expect("a pty");
    command
        .env("TERM", "xterm")
        .stdin(Stdio::from(pty.slave.try_clone().expect("slave fd")))
        .stdout(Stdio::from(pty.slave.try_clone().expect("slave fd")))
        .stderr(Stdio::from(pty.slave));
    // A session of its own with the pty as its terminal, as a shell gives
    // it: without one a resize signals nobody.
    #[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
    // SAFETY: setsid and ioctl are async-signal-safe, and fd 0 is the pty by then.
    unsafe {
        command.pre_exec(|| {
            nix::unistd::setsid()?;
            take_as_controlling_terminal(0, 0)?;
            Ok(())
        });
    }
    let child = command.spawn().expect("wormhole binary should spawn");
    // A `Command` keeps the stdio handles it was given. Held past the
    // spawn, its copies of the slave keep the pty open from this side, so
    // the read below never reaches end-of-file and the test hangs instead
    // of finishing. Taken by value for exactly this reason.
    drop(command);

    // Killed through the `Child`, never by pid: a pid the system has
    // already handed to somebody else must not be signalled.
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    let watched = std::sync::Arc::clone(&child);
    std::thread::spawn(move || {
        if waiting.recv_timeout(PATIENCE).is_err() {
            let _ = watched.lock().expect("the child").kill();
        }
    });

    let mut master = std::fs::File::from(pty.master);
    let mut before = String::new();
    let mut after = String::new();
    let mut buffer = [0u8; 4096];
    let mut answered = 0;
    let mut since = String::new();
    let mut resized_at: Option<Instant> = None;
    let mut redrawn_in = None;
    loop {
        let read = match master.read(&mut buffer) {
            Ok(0) => break,
            Ok(bytes) => String::from_utf8_lossy(&buffer[..bytes]).into_owned(),
            // The child closed the last slave fd: nothing more is coming.
            Err(e) if e.raw_os_error() == Some(nix::errno::Errno::EIO as i32) => break,
            Err(e) => panic!("cannot read the pty: {e}"),
        };
        if answered > 0 || resized_at.is_some() {
            after.push_str(&read);
        } else {
            before.push_str(&read);
        }
        since.push_str(&read);
        let Some(&(wait_for, answer)) = steps.get(answered) else {
            continue;
        };
        // Resized, and this is the redraw it caused. Answering before it
        // would race it: the screen could read the key and leave before
        // it ever looked at the new size.
        if let Some(at) = resized_at.filter(|_| answered == 0) {
            redrawn_in = Some(at.elapsed());
            master.write_all(answer).expect("answer the screen");
            answered += 1;
            since.clear();
            continue;
        }
        if !shown(&since).contains(wait_for) {
            continue;
        }
        if let Some(to) = resize.filter(|_| answered == 0) {
            #[expect(
                unsafe_code,
                reason = "an ioctl on a pty this test owns, with a size it owns"
            )]
            // SAFETY: the fd is the master this function holds, the size a live value.
            unsafe {
                use std::os::fd::AsRawFd;
                set_terminal_size(master.as_raw_fd(), &winsize(to)).expect("resize the terminal");
            }
            resized_at = Some(Instant::now());
            continue;
        }
        master.write_all(answer).expect("answer the screen");
        answered += 1;
        since.clear();
    }
    let status = child.lock().expect("the child").wait().expect("it exits");
    let _ = done.send(());
    assert!(
        answered == steps.len(),
        "never drew {:?} or never redrew:\n{before}{after}",
        steps.get(answered).map(|step| step.0)
    );
    Driven {
        before,
        after,
        status,
        redrawn_in,
    }
}

/// A gzipped tarball of `content`, and its sha256 — what `[image] base`
/// wants. One body, because every test that builds an image needs it and
/// two spellings would drift on what `--exclude` or `--auto-compress`
/// mean here.
pub fn tarball_of(dir: &Path, content: &Path) -> (String, String) {
    let tarball = dir.join("rootfs.tar.gz");
    let tar = Command::new("tar")
        .arg("--create")
        .arg("--gzip")
        .arg("--file")
        .arg(&tarball)
        .arg("--directory")
        .arg(content)
        .arg(".")
        .status()
        .expect("tar should run");
    assert!(tar.success(), "tar failed");

    let bytes = std::fs::read(&tarball).expect("tarball readable");
    (
        tarball.display().to_string(),
        wormhole_core::sha256_hex(&bytes),
    )
}

/// The smallest rootfs that is a rootfs: one file, no shell. Enough for
/// every test whose recipe installs nothing, and so starts no build box.
pub fn rootfs_tarball(dir: &Path) -> (String, String) {
    let content = dir.join("content");
    std::fs::create_dir_all(content.join("bin")).expect("rootfs layout");
    std::fs::write(content.join("bin/hello"), "#!/bin/sh\necho hi\n").expect("rootfs file");
    tarball_of(dir, &content)
}

/// A rootfs holding the host's own copies of `tools` under `/bin`, with
/// the libraries they need: enough for a box to run a script.
///
/// The libraries come from `ldd`, not from a list: the host may be glibc
/// or musl and the test must not care which.
#[cfg(feature = "kernel-tests")]
pub fn rootfs_with(dir: &Path, tools: &[&str]) -> (String, String) {
    let content = dir.join("content");
    std::fs::create_dir_all(content.join("bin")).expect("rootfs layout");
    for tool in tools {
        let host = on_path(tool);
        // Copied through any link, under the tool's own name: a
        // multi-call binary answers to the name it is run as.
        std::fs::copy(&host, content.join("bin").join(tool)).expect("a tool to put in it");
        install_libraries(&host, &content);
    }
    tarball_of(dir, &content)
}

#[cfg(feature = "kernel-tests")]
fn on_path(tool: &str) -> std::path::PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").expect("a PATH"))
        .map(|dir| dir.join(tool))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("the host has no {tool} for the test image"))
}

#[cfg(feature = "kernel-tests")]
fn install_libraries(binary: &Path, content: &Path) {
    let ldd = Command::new("ldd")
        .arg(binary)
        .output()
        .expect("ldd should run");
    for line in String::from_utf8_lossy(&ldd.stdout).lines() {
        // `name => /found/there (0x…)`, or `/the/loader (0x…)` alone.
        let (asked, found) = match line.split_once("=> ") {
            Some((asked, found)) => (asked.trim(), found.split_whitespace().next()),
            None => (line.split_whitespace().next().unwrap_or_default(), None),
        };
        let Some(library) = found.or(Some(asked)).filter(|path| path.starts_with('/')) else {
            continue;
        };
        // Where it was found, and where it is asked for by full path: the
        // loader is named absolutely in the binary, and on a merged-usr
        // host that is not where `ldd` says it lives.
        for at in [asked, library] {
            if !at.starts_with('/') {
                continue;
            }
            let target = content.join(at.trim_start_matches('/'));
            std::fs::create_dir_all(target.parent().expect("a directory")).expect("library dir");
            std::fs::copy(library, &target).expect("library");
        }
    }
}

/// The one image a test built.
pub fn one_image(data_home: &Path) -> std::path::PathBuf {
    let mut images: Vec<std::path::PathBuf> = std::fs::read_dir(data_home.join("wormhole/images"))
        .expect("images dir")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(images.len(), 1, "{images:?}");
    images.pop().expect("one image")
}

/// Everything a run wrote, in the order a person would read it.
pub fn said(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A box record built through the real type, so a field that changes is a
/// compile error in the fixture rather than a test that quietly stops
/// covering it.
pub fn a_record(workspace: &Path, id: &str, alias: Option<&str>) -> wormhole_core::home::Record {
    wormhole_core::home::Record {
        key: wormhole_core::paths::box_key(workspace, id),
        id: id.to_owned(),
        workspace: workspace.to_owned(),
        earlier: Vec::new(),
        role: None,
        source: None,
        alias: alias.map(str::to_owned),
        name: Some("architect".to_owned()),
        agent: Some("claude".to_owned()),
        ssh_hosts: None,
        created_unix: 1,
        started_unix: 2,
    }
}

/// A kept box on disk: its home, its record, and one file standing in for
/// everything an agent leaves behind. Returns the home.
pub fn keep_box(data_home: &Path, record: &wormhole_core::home::Record) -> std::path::PathBuf {
    let home = wormhole_core::paths::home_dir(data_home, &record.key);
    std::fs::create_dir_all(&home).expect("home");
    let file = wormhole_core::paths::record_file(data_home, &record.key);
    std::fs::create_dir_all(file.parent().expect("records dir")).expect("records dir");
    std::fs::write(file, wormhole_core::home::to_toml(record).expect("toml")).expect("record");
    std::fs::write(home.join("history.jsonl"), "what the agent knew\n").expect("history");
    home
}

/// A directory under `under`, made and canonical, so it compares equal to
/// the workspace path a box records.
pub fn a_dir(under: &Path, name: &str) -> std::path::PathBuf {
    let dir = under.join(name);
    std::fs::create_dir_all(&dir).expect("dir");
    dir.canonicalize().expect("canonical dir")
}

/// The record the host keeps for the box living in `home`.
pub fn kept_record(data_home: &Path, home: &Path) -> wormhole_core::home::Record {
    let key = home
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a home is named by its key");
    let file = wormhole_core::paths::record_file(data_home, key);
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("no host-side record at {}: {e}", file.display()));
    wormhole_core::home::parse(&text, key).expect("a valid record")
}
