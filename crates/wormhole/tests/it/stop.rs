//! Stopping a box: `d` in the panel and `wormhole stop <id>`, against a real
//! box directory and a real pid.

use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{SigSet, SigmaskHow, Signal, sigprocmask};

use crate::common::on_a_terminal;
use crate::common::sandbox::{Sandbox, an_entry, stderr};
use wormhole_core::registry;

const BOX_ID: &str = "0123456789ab";
const ALIAS: &str = "api";

/// Stands in for a box's PID 1. Never exits on its own, so when it is gone,
/// wormhole stopped it.
fn an_init() -> Child {
    Command::new("sleep")
        .arg("300")
        .spawn()
        .expect("a process to stand in for the box's init")
}

/// The registry entry and the pidfile a running box leaves on the host. One
/// pid plays both the `wormhole box` process and the boxed init: a stop reads
/// both from the same place.
fn a_running_box(sandbox: &Sandbox, pid: u32) {
    let mut entry = an_entry(pid, sandbox.workspace(), BOX_ID);
    entry.alias = Some(ALIAS.to_owned());
    let box_dir = sandbox.register(&entry);
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("the init's stat");
    let started = registry::start_time(&stat).expect("a start time");
    std::fs::write(box_dir.join("init.pid"), registry::init_line(pid, started)).expect("init.pid");
}

/// The kept home behind that box, without which nothing lists it.
fn a_kept_home(sandbox: &Sandbox) {
    let mut record = crate::common::a_record(sandbox.workspace(), BOX_ID, None);
    record.name = None;
    record.agent = None;
    sandbox.keep(&record);
}

/// Waits for the process to end: a signal is delivered when the kernel gets
/// to it, so one read would pass or fail on the scheduler.
fn ended(child: &mut Child) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("cannot wait for the init: {e}"),
        }
    }
    false
}

#[test]
fn d_in_the_panel_ends_the_box_it_is_pointed_at() {
    let sandbox = Sandbox::new();
    let mut init = an_init();
    a_running_box(&sandbox, init.id());
    a_kept_home(&sandbox);

    // `d` stops, `q` quits. The stop is done before the next key is read.
    let seen = on_a_terminal(sandbox.command(&[]), "d stop", b"dq");

    let stopped = ended(&mut init);
    if !stopped {
        let _ = init.kill();
    }
    assert!(stopped, "`d` left the box's init running");
    assert!(
        seen.contains("stopping"),
        "the panel did not say it is stopping: {seen}"
    );
}

#[test]
fn stop_ends_the_box_by_the_name_you_gave_it() {
    let sandbox = Sandbox::new();
    let mut init = an_init();
    a_running_box(&sandbox, init.id());
    a_kept_home(&sandbox);

    let out = sandbox.wormhole(&["stop", ALIAS]);

    let stopped = ended(&mut init);
    if !stopped {
        let _ = init.kill();
    }
    assert!(
        stopped,
        "`wormhole stop {ALIAS}` left the box running: {}",
        stderr(&out)
    );
    assert!(out.status.success(), "{}", stderr(&out));
}

/// An init that does `on_term` on SIGTERM. Returned once the trap is set:
/// a signal before it would end the shell the default way.
fn an_init_that(on_term: &str, dir: &std::path::Path) -> Child {
    // `wait`, unlike a foreground `sleep`, gives way to a trapped signal at once.
    let script =
        format!("trap '{on_term}' TERM; touch trapped; while :; do sleep 0.1 & wait $!; done");
    // Null stdio: the `sleep` left behind must not hold the test's output open.
    let init = Command::new("sh")
        .args(["-c", &script])
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a process to stand in for the box's init");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.join("trapped").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    init
}

#[test]
fn stop_asks_the_box_to_end_before_it_kills_it() {
    let sandbox = Sandbox::new();
    let mut init = an_init_that("echo asked > said; exit 0", sandbox.path());
    a_running_box(&sandbox, init.id());
    a_kept_home(&sandbox);

    let out = sandbox.wormhole(&["stop", BOX_ID]);

    assert!(ended(&mut init), "{}", stderr(&out));
    let said = std::fs::read_to_string(sandbox.path().join("said")).unwrap_or_default();
    assert_eq!(said, "asked\n");
}

/// A process with SIGTERM blocked: a TERM sent to it stays pending, where
/// the test can see it, instead of ending it some time later.
fn a_stranger() -> Child {
    let mut command = Command::new("sleep");
    command.arg("300");
    #[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
    // SAFETY: sigprocmask is async-signal-safe and touches only the child.
    unsafe {
        command.pre_exec(|| {
            sigprocmask(
                SigmaskHow::SIG_BLOCK,
                Some(&SigSet::from(Signal::SIGTERM)),
                None,
            )?;
            Ok(())
        });
    }
    command
        .spawn()
        .expect("a process to stand in for a stranger")
}

/// Whether a SIGTERM waits for `pid`, sent to it or to its group.
fn term_pending(pid: u32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("its status");
    status
        .lines()
        .filter_map(|line| {
            line.strip_prefix("SigPnd:")
                .or_else(|| line.strip_prefix("ShdPnd:"))
        })
        .any(|mask| {
            let mask = u64::from_str_radix(mask.trim(), 16).expect("a signal mask");
            mask & 1 << (nix::libc::SIGTERM - 1) != 0
        })
}

#[test]
fn stop_never_signals_a_process_that_took_the_inits_pid() {
    let lines: [fn(u32) -> String; 2] = [|pid| format!("{pid}\n"), |pid| format!("{pid} 1\n")];
    for line in lines {
        let sandbox = Sandbox::new();
        let mut stranger = a_stranger();
        a_running_box(&sandbox, stranger.id());
        let pidfile = wormhole_core::paths::box_dir(sandbox.data(), stranger.id()).join("init.pid");
        let written = line(stranger.id());
        std::fs::write(pidfile, &written).expect("init.pid");
        a_kept_home(&sandbox);

        let _ = sandbox.wormhole(&["stop", BOX_ID]);

        let asked = term_pending(stranger.id());
        let survived = matches!(stranger.try_wait(), Ok(None));
        let _ = stranger.kill();
        let _ = stranger.wait();
        assert!(!asked, "stop asked a stranger to end, init.pid {written:?}");
        assert!(survived, "stop killed a stranger, init.pid {written:?}");
    }
}

#[test]
fn stopping_a_box_that_is_not_running_says_so() {
    let sandbox = Sandbox::new();
    let out = sandbox.wormhole(&["stop", BOX_ID]);

    assert!(!out.status.success());
    let said = stderr(&out);
    assert!(said.contains(BOX_ID), "{said}");
    assert!(said.contains("wormhole ps"), "{said}");
}
