//! Fact gathering for `wormhole doctor`. Each probe reads a file, runs a
//! syscall, or spawns a child; the judgement — message and severity —
//! lives in `wormhole_core::doctor::outcome`.

use std::fs;
use std::process::Command;

use wormhole_core::doctor::{Outcome, Probe, ProbeResult, outcome};

pub fn run_all() -> Vec<ProbeResult> {
    Probe::ALL
        .into_iter()
        .map(|probe| ProbeResult {
            probe,
            outcome: run(probe),
        })
        .collect()
}

fn run(probe: Probe) -> Outcome {
    match probe {
        Probe::UserNamespaces => outcome::userns(userns_probe()),
        Probe::MaxUserNamespaces => max_user_namespaces(),
        Probe::ConfinedPaths => outcome::confined_paths(
            crate::confined::Confined::beneath(std::path::Path::new("/"))
                .and_then(|root| root.handle("."))
                .map(|_| ()),
        ),
        Probe::CgroupDelegation => cgroup_delegation(),
        Probe::Reflink => outcome::reflink(reflink_copy()),
    }
}

/// Read `path` and judge its content; a read error is its own failure.
fn read_and_check(path: &str, check: impl FnOnce(&str) -> Outcome) -> Outcome {
    match fs::read_to_string(path) {
        Ok(content) => check(&content),
        Err(e) => Outcome::Fail(format!("cannot read {path}: {e}")),
    }
}

fn max_user_namespaces() -> Outcome {
    read_and_check(
        "/proc/sys/user/max_user_namespaces",
        outcome::max_user_namespaces,
    )
}

fn cgroup_delegation() -> Outcome {
    let uid = nix::unistd::getuid();
    let path =
        format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/cgroup.controllers");
    // No file means no controllers delegated, which the grader treats as
    // informational: only `[limits]` needs delegation, and a start that
    // asks for a limit it cannot apply refuses on its own. Failing closed
    // here would say the host cannot run a box it runs fine.
    let content = fs::read_to_string(&path).unwrap_or_default();
    outcome::cgroup_delegation(&content)
}

/// `cp --reflink=always` in the data home, where a box's root is copied
/// from its image: whether that copy is free or the whole image again.
fn reflink_copy() -> Result<bool, String> {
    let data = crate::data_home().join("wormhole");
    fs::create_dir_all(&data).map_err(|e| format!("cannot create {}: {e}", data.display()))?;
    let dir = tempfile::tempdir_in(&data)
        .map_err(|e| format!("cannot create a temp dir in {}: {e}", data.display()))?;
    let src = dir.path().join("src");
    fs::write(&src, b"probe").map_err(|e| format!("cannot write probe file: {e}"))?;
    let output = Command::new("cp")
        .arg("--reflink=always")
        .arg(&src)
        .arg(dir.path().join("dst"))
        .output()
        .map_err(|e| format!("cannot run cp: {e}"))?;
    Ok(output.status.success())
}

/// Runs `wormhole __probe`, which tries a user namespace in a process
/// of its own: a failed unshare must not be this process's.
fn userns_probe() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let output = Command::new(exe)
        .arg("__probe")
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// Child side of `userns_probe`. Exits the process.
pub fn child_probe() -> ! {
    let entered = nix::sched::unshare(nix::sched::CloneFlags::CLONE_NEWUSER);
    match entered {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
