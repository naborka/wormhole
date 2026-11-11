//! `wormhole attach`: a second terminal into a running box.

use std::path::Path;

use crate::confined::Confined;
use crate::records::{live_boxes, read_baked_env, report_problems, write_baked_env};
use crate::start::refuse_unfilled;
use crate::{boundary, data_home, fail, host_env, terminfo, usage};
use wormhole_core::{boxenv, home, paths, registry, run};

/// The running box `wanted` names by id or alias. Exits with a refusal
/// when none does.
pub(crate) fn running_box(data_home: &Path, wanted: &str) -> registry::Entry {
    let (live, problems) = live_boxes(data_home).unwrap_or_else(|e| fail(&e));
    // Said before the refusal: an unreadable entry may be the box asked for.
    report_problems(&problems);
    // The rule a kept box is found by, so `stop api` and `box --id api`
    // never mean two boxes.
    live.into_iter()
        .find(|entry| home::answers_to(&entry.box_id, entry.alias.as_deref(), wanted))
        .unwrap_or_else(|| {
            fail(&format!(
                "no box {wanted} is running; `wormhole ps` lists the running ones \
                 and `--all` every kept one"
            ))
        })
}

/// The host pid of the box's PID 1. `id` is the pid of the `wormhole box`
/// that owns the box.
pub(crate) fn init_pid(data_home: &Path, id: u32) -> Result<u32, String> {
    let file = paths::box_dir(data_home, id).join("init.pid");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read the box's init pid: {e}"))?;
    text.trim()
        .parse()
        .map_err(|_| format!("corrupt init.pid: {text:?}"))
}

pub(crate) fn attach(args: &[String]) -> ! {
    let parsed = run::parse_attach_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    attach_box(&parsed.id, parsed.command, &parsed.env)
}

fn attach_box(id: &str, command: Vec<String>, env_args: &[run::EnvArg]) -> ! {
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    let host = host_env();
    let box_dir = paths::box_dir(&data_home, entry.pid);
    let baked = read_baked_env(&box_dir).unwrap_or_else(|e| fail(&e));
    let (refreshed, changes) = boxenv::refresh(&baked, env_args, &host);
    refuse_unfilled(env_args, &refreshed);
    if let Some(line) = boxenv::diff_line(&changes) {
        println!("{line}");
    }
    if !changes.is_empty() {
        write_baked_env(&box_dir, &refreshed);
    }
    let env = boxenv::to_env(&refreshed);
    // This terminal is rarely the one the box started in. Its description
    // is carried in before the join, or the box could not look it up. Best
    // effort: a terminal the host cannot describe stays as it is.
    if let Ok(kept) = Confined::beneath(&paths::home_dir(&data_home, &entry.key())) {
        terminfo::carry(&host, &kept);
    }
    let init = init_pid(&data_home, entry.pid).unwrap_or_else(|e| fail(&e));
    boundary::attach(init, &entry.workspace, &command, env)
}
