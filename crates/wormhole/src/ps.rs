//! `wormhole ps`: what is running, what is kept, and one box in full.

use std::path::Path;

use crate::records::{read_baked_env, report_problems};
use crate::{box_listings, data_home, fail, now_unix, usage};
use wormhole_core::{boxenv, home, paths, run};

/// Lists running boxes and reaps entries whose process is gone — a box
/// that died without cleanup must not haunt the listing forever.
///
/// `--all` lists every box this host keeps, running or idle. An idle box
/// is exactly the thing you resume, so leaving it invisible would make it
/// unreachable in practice however well it was kept. An id or name shows
/// that one box and, while it runs, the environment it runs under.
pub(crate) fn ps(args: &[String]) -> ! {
    let parsed = run::parse_ps_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let scan = box_listings(&data_home).unwrap_or_else(|e| fail(&e));
    report_problems(&scan.problems);
    let now = now_unix();
    match parsed {
        run::PsArgs::All => print_boxes(&scan.boxes, now, home::NO_BOXES_YET),
        run::PsArgs::Running => {
            let running: Vec<home::Listing> = scan
                .boxes
                .into_iter()
                .filter(|listing| listing.running.is_some())
                .collect();
            print_boxes(&running, now, home::NO_BOXES_RUNNING);
        }
        run::PsArgs::One(wanted) => {
            let listing = home::listed(&scan.boxes, &wanted)
                .unwrap_or_else(|| fail(&home::no_box_found(&wanted)));
            print!("{}", home::list(std::slice::from_ref(listing), now));
            // The `+N` on the row, spelled out. A fact reachable only
            // from a panel is a fact no script can have.
            print!(
                "\n{}",
                home::served_block(&home::served(&listing.record, &|path: &Path| path.is_dir()))
            );
            if let Some(pid) = listing.running
                && let Ok(baked) = read_baked_env(&paths::box_dir(&data_home, pid))
            {
                print!("\n{}", boxenv::table(&baked));
            }
        }
    }
    std::process::exit(0);
}

/// The one table, or the caller's own words for an empty one.
fn print_boxes(boxes: &[home::Listing], now_unix: u64, empty: &str) {
    if boxes.is_empty() {
        println!("{empty}");
    } else {
        print!("{}", home::list(boxes, now_unix));
    }
}
