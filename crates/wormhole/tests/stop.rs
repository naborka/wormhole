//! Stopping a box: `d` in the panel and `wormhole stop <id>`, against a real
//! box directory and a real pid.

use std::process::{Child, Command};
use std::time::{Duration, Instant};

mod common;
use common::on_a_terminal;
use common::sandbox::{Sandbox, an_entry, stderr};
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
    let mut record = common::a_record(sandbox.workspace(), BOX_ID, None);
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
    on_a_terminal(sandbox.command(&[]), "d stop", b"dq");

    let stopped = ended(&mut init);
    if !stopped {
        let _ = init.kill();
    }
    assert!(stopped, "`d` left the box's init running");
}

#[test]
fn d_on_an_idle_box_says_why_on_the_screen() {
    let sandbox = Sandbox::new();
    a_kept_home(&sandbox);

    let seen = on_a_terminal(sandbox.command(&[]), "d stop", b"dq");

    assert!(seen.contains("not running"), "{seen}");
}

#[test]
fn d_on_a_running_box_says_so_at_once() {
    let sandbox = Sandbox::new();
    let mut init = an_init();
    a_running_box(&sandbox, init.id());
    a_kept_home(&sandbox);

    let seen = on_a_terminal(sandbox.command(&[]), "d stop", b"dq");

    let stopped = ended(&mut init);
    if !stopped {
        let _ = init.kill();
    }
    assert!(seen.contains("stopping"), "{seen}");
}

#[test]
fn stop_ends_the_box_by_either_form() {
    for wanted in [BOX_ID, ALIAS] {
        let sandbox = Sandbox::new();
        let mut init = an_init();
        a_running_box(&sandbox, init.id());
        a_kept_home(&sandbox);

        let out = sandbox.wormhole(&["stop", wanted]);

        let stopped = ended(&mut init);
        if !stopped {
            let _ = init.kill();
        }
        assert!(
            stopped,
            "`wormhole stop {wanted}` left the box running: {}",
            stderr(&out)
        );
        assert!(out.status.success(), "{wanted}: {}", stderr(&out));
    }
}

/// An init that does `on_term` on SIGTERM. Returned once the trap is set:
/// a signal before it would end the shell the default way.
fn an_init_that(on_term: &str, dir: &std::path::Path) -> Child {
    let script = format!("trap '{on_term}' TERM; touch trapped; while :; do sleep 0.1; done");
    let init = Command::new("sh")
        .args(["-c", &script])
        .current_dir(dir)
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

#[test]
fn stop_ends_a_box_that_ignores_the_request() {
    let sandbox = Sandbox::new();
    let mut init = an_init_that("", sandbox.path());
    a_running_box(&sandbox, init.id());
    a_kept_home(&sandbox);

    let out = sandbox.wormhole(&["stop", BOX_ID]);

    let stopped = ended(&mut init);
    if !stopped {
        let _ = init.kill();
    }
    assert!(stopped, "{}", stderr(&out));
}

#[test]
fn stop_never_signals_a_process_that_took_the_inits_pid() {
    let lines: [fn(u32) -> String; 2] = [|pid| format!("{pid}\n"), |pid| format!("{pid} 1\n")];
    for line in lines {
        let sandbox = Sandbox::new();
        let mut stranger = an_init();
        a_running_box(&sandbox, stranger.id());
        let pidfile = wormhole_core::paths::box_dir(sandbox.data(), stranger.id()).join("init.pid");
        std::fs::write(pidfile, line(stranger.id())).expect("init.pid");
        a_kept_home(&sandbox);

        let _ = sandbox.wormhole(&["stop", BOX_ID]);
        std::thread::sleep(Duration::from_millis(200));

        let survived = matches!(stranger.try_wait(), Ok(None));
        let _ = stranger.kill();
        assert!(survived, "stop killed a process that is not the box's init");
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
