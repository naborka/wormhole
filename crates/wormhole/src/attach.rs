//! `wormhole attach`: a second terminal into a running box.

use std::path::Path;

use crate::confined::Confined;
use crate::records::{live_boxes, read_baked_env, report_problems, write_baked_env};
use crate::start::refuse_unfilled;
use crate::{boundary, data_home, fail, host_env, terminfo, usage};
use wormhole_core::{boxenv, home, paths, registry, run};

/// The running box an id names, or the refusal that says what lists them.
///
/// One reader, so "no box by that id" cannot fork across the commands that
/// ask it — which it already had, with `attach` and `stop` giving two
/// answers to one question.
pub(crate) fn running_box(data_home: &Path, wanted: &str) -> registry::Entry {
    let (live, problems) = live_boxes(data_home).unwrap_or_else(|e| fail(&e));
    // An entry we could not read may be the very box being asked for, so
    // the reason is said before the refusal rather than swallowed by it.
    report_problems(&problems);
    // The same rule a kept box is found by, so `stop api` and
    // `box --id api` can never mean two different boxes.
    live.into_iter()
        .find(|entry| home::answers_to(&entry.box_id, entry.alias.as_deref(), wanted))
        .unwrap_or_else(|| {
            fail(&format!(
                "no box {wanted} is running; `wormhole ps` lists the running ones \
                 and `--all` every kept one"
            ))
        })
}

/// The host pid of a box's PID 1, from the pidfile beside its root copy.
/// One reader, so "what init.pid is" cannot fork; callers pick loud or
/// quiet on the Result.
pub(crate) fn init_pid(data_home: &Path, id: u32) -> Result<u32, String> {
    let file = paths::box_dir(data_home, id).join("init.pid");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read the box's init pid: {e}"))?;
    text.trim()
        .parse()
        .map_err(|_| format!("corrupt init.pid: {text:?}"))
}

/// Joins a running box by its `wormhole ps` id.
pub(crate) fn attach(args: &[String]) -> ! {
    let parsed = run::parse_attach_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    attach_box(&parsed.id, parsed.command, &parsed.env)
}

/// Runs `command` in the running box, on this terminal. The agent stays
/// in the terminal the box was started in.
///
/// Takes the same id everything else does. A box is named one way in this
/// CLI, so what `ps` prints is what `attach` and `--id` accept.
fn attach_box(id: &str, command: Vec<String>, env_args: &[run::EnvArg]) -> ! {
    let data_home = data_home();
    let entry = running_box(&data_home, id);
    // The baked env, refreshed: the attacher's host wins where it is set,
    // the baked value survives where it is not, fixed never moves.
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
    // Attaching brings a second terminal, and it is rarely the one the box
    // was started in. Its description is carried in before the join, or
    // this terminal would be named to the box without being resolvable in
    // it. A terminal the host itself cannot describe is left as it is:
    // there is nothing truer to say about it from here.
    if let Ok(kept) = Confined::beneath(&paths::home_dir(&data_home, &entry.key())) {
        terminfo::carry(&host, &kept);
    }
    let init = init_pid(&data_home, entry.pid).unwrap_or_else(|e| fail(&e));
    boundary::attach(init, &entry.workspace, &command, env)
}
