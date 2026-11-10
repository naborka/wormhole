//! `wormhole gc`: everything the data home holds, what can be proven
//! about each thing, and giving back what was asked for.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::records::{alive, box_dir_pid, read_record, running_entry};
use crate::{data_home, image, lock, roles, usage};
use wormhole_core::{gc, home, manifest, paths, recipe, registry, run};

/// Lists by default: removing a home or an image is something a person
/// asks for, not something a listing does.
pub(crate) fn gc_cmd(args: &[String]) -> ! {
    let sweep = run::parse_gc_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let items = store_items(&data_home);
    // Partitioned once, so what the report describes and what the loop
    // removes are the same set rather than two answers that have to agree.
    let plan = gc::plan(&items, sweep);
    print!("{}", gc::report(&items, sweep, &plan));
    let refused = if sweep.delete {
        give_back(&plan, true)
    } else {
        0
    };
    std::process::exit(i32::from(refused > 0));
}

/// Everything the data home holds, with what can be proven about each.
///
/// One walk, so `wormhole gc` and the store tab are looking at the same
/// store rather than at two answers that have to agree.
pub(crate) fn store_items(data_home: &Path) -> Vec<gc::Item> {
    let mut items = Vec::new();
    // What the store is keeping something alive for, gathered as the walks
    // go: the digests running boxes are using, and the recipes kept ones
    // start from.
    let mut referenced = BTreeSet::new();
    let mut running = BTreeMap::new();

    // A dead box's directory holds a whole root copy. Walked once and
    // never reaped here: `ps` and the panel reap, and a reap in the middle
    // of a scan renames the very tree this loop has just measured.
    for entry in read_dir(&paths::boxes_dir(data_home)) {
        let path = entry.path();
        let verdict = match box_dir_pid(&path) {
            Some(pid) if alive(pid) => {
                // A running box was copied from its image, and under
                // `rootfs = "readonly"` it *is* the image. Its entry says
                // which, so nothing can delete a box's root in flight.
                if let Some(entry) = running_entry(&path) {
                    referenced.extend(image_digest(&entry));
                    running.insert(entry.key(), pid);
                }
                gc::Verdict::Live(format!("pid {pid} is running"))
            }
            Some(pid) => gc::Verdict::Dead(format!("pid {pid} is gone")),
            None => gc::Verdict::Dead("a reap that never finished".to_owned()),
        };
        items.push(gc::Item {
            bytes: tree_bytes(&path),
            path,
            verdict,
            guard: None,
        });
    }

    // A kept home outlives the workspaces it ran in. What proves it dead is
    // that nothing can start it again, which its record and its recipe say
    // together. Images, bases and artifacts are each named by a digest,
    // and a recipe names every digest the store keeps on its behalf — so
    // the same reads turn "nothing records this" into a proof below. The
    // homes are walked once, each distinct recipe read once.
    let mut keys = BTreeSet::new();
    let mut recipes = BTreeMap::new();
    let mut complete = true;
    for entry in read_dir(&paths::homes_dir(data_home)) {
        let path = entry.path();
        let Some(key) = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let record = read_record(data_home, &key).ok();
        let guard = Some(paths::lock_file(data_home, &key));
        let process = running.get(&key).copied();
        keys.insert(key);
        // A home that could not be read is a recipe that could not be
        // asked, so it counts against completeness like an unreadable one.
        let Some(record) = record else {
            complete = false;
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict: gc::home_verdict(None),
                path,
                guard,
            });
            continue;
        };
        let read = read_recipe(&record, &mut recipes);
        let workspace = record.workspace.display().to_string();
        let verdict = gc::home_verdict(Some(gc::Evidence {
            running: process,
            workspace: &workspace,
            any_workspace_exists: record.workspaces().any(Path::is_dir),
            recipe: gc::recipe(&record, read, Path::is_dir),
        }));
        // A dead box keeps nothing alive. Any other whose recipe could not
        // be read may be the very one that references an image, so the
        // answer says so rather than proving something on a gap in the
        // evidence.
        match read {
            _ if matches!(verdict, gc::Verdict::Dead(_)) => {}
            Some(manifest) => referenced.extend(recipe::referenced_digests(&manifest.image)),
            None => complete = false,
        }
        items.push(gc::Item {
            bytes: tree_bytes(&path),
            verdict,
            path,
            guard,
        });
    }

    // A lock and a record each belong to a home, and the file's stem is
    // exactly the key that home is named by, so the keys just gathered
    // answer this without a stat each.
    type Judge = fn(&str, &BTreeSet<String>) -> gc::Verdict;
    let beside_homes: [(PathBuf, Judge); 2] = [
        (paths::locks_dir(data_home), gc::lock_verdict),
        (paths::records_dir(data_home), gc::kept_verdict),
    ];
    for (dir, verdict) in beside_homes {
        for entry in read_dir(&dir) {
            let path = entry.path();
            let Some(key) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict: verdict(key, &keys),
                path,
                guard: None,
            });
        }
    }

    for (dir, what) in [
        (paths::images_dir(data_home), "image"),
        (paths::bases_dir(data_home), "base"),
        (paths::artifacts_dir(data_home), "artifact"),
    ] {
        for entry in read_dir(&dir) {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            // A tree still being assembled is its builder's, not a digest
            // nobody references.
            let (verdict, guard) = match name.strip_suffix(paths::PARTIAL) {
                Some(digest) => {
                    let claim = paths::build_lock(data_home, digest);
                    (gc::partial_verdict(lock::held(&claim), what), Some(claim))
                }
                None => (gc::built_verdict(name, &referenced, complete, what), None),
            };
            items.push(gc::Item {
                bytes: tree_bytes(&path),
                verdict,
                path,
                guard,
            });
        }
    }

    // A box keeps its role by name or by the ref it was typed as, so a
    // commit is wanted for as long as either still points at it.
    let (mut pinned, pins_read) = roles::pinned_commits();
    pinned.extend(typed_commits(data_home, &keys));
    for entry in read_dir(&paths::checkouts_dir(data_home)) {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let (verdict, guard) = match name.strip_suffix(paths::PARTIAL) {
            Some(commit) => {
                let claim = paths::build_lock(data_home, commit);
                (
                    gc::partial_verdict(lock::held(&claim), "checkout"),
                    Some(claim),
                )
            }
            None => (
                gc::checkout_verdict(paths::checkout_commit(name), &pinned, pins_read),
                None,
            ),
        };
        items.push(gc::Item {
            bytes: tree_bytes(&path),
            verdict,
            path,
            guard,
        });
    }

    // Biggest first: what is worth deciding about is what is worth seeing.
    items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
    items
}

/// Removes what a plan has taken, and counts what would not go.
///
/// The loud form when a person asked at a command line: space that did
/// not come back must never be reported as though it had. The panel says
/// the same thing on its own screen, so it asks for the quiet one.
fn give_back(plan: &gc::Plan<'_>, loud: bool) -> usize {
    let mut refused = 0usize;
    for item in &plan.take {
        // Removed only under the claim that guards it: the scan read the
        // store a moment ago, and a box may have started since.
        let removed = match &item.guard {
            None => image::remove(&item.path),
            Some(guard) => lock::try_lock(guard).and_then(|claim| match claim {
                Some(_held) => image::remove(&item.path),
                None => Err(format!("{} is in use; left alone", item.path.display())),
            }),
        };
        match removed {
            Ok(()) if loud => println!("removed {}", item.path.display()),
            Ok(()) => {}
            Err(why) => {
                if loud {
                    eprintln!("wormhole: {why}");
                }
                refused += 1;
            }
        }
    }
    refused
}

/// `x` on the store tab: give back everything this sweep has proven.
pub(crate) fn sweep_store(data_home: &Path, unreferenced: bool) -> Result<(), String> {
    let sweep = gc::Sweep {
        delete: true,
        unreferenced,
    };
    let items = store_items(data_home);
    let plan = gc::plan(&items, sweep);
    match give_back(&plan, false) {
        0 => Ok(()),
        refused => Err(format!(
            "{refused} of {} could not be given back",
            plan.take.len()
        )),
    }
}

/// The commits kept boxes name outright: a box started as
/// `--role <url>@<sha>` records that ref, with no installed name behind it.
fn typed_commits(data_home: &Path, keys: &BTreeSet<String>) -> Vec<String> {
    keys.iter()
        .filter_map(|key| read_record(data_home, key).ok())
        .filter_map(|record| record.role_ref())
        .filter_map(|typed| wormhole_core::source::parse_ref(&typed).ok())
        .map(|pinned| pinned.sha)
        .collect()
}

fn image_digest(entry: &registry::Entry) -> Option<String> {
    Path::new(&entry.image)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
}

/// A kept box's recipe: its workspace's own manifest, or the role it was
/// made from. `None` when it cannot be read — a role removed, a manifest
/// since made invalid.
///
/// Boxes commonly share a role, so each distinct recipe is read once: a
/// role reads the same wherever its boxes ran, and a workspace's own file
/// is that workspace's.
///
/// Never the launch resolver: that one may fetch a pinned commit and stop
/// for a confirm, and a listing that reaches the network or seizes the
/// terminal is not a listing. Reading is all this needs, so reading is all
/// it is allowed.
fn read_recipe<'a>(
    record: &home::Record,
    read: &'a mut BTreeMap<(Option<String>, Option<PathBuf>), Option<manifest::Manifest>>,
) -> Option<&'a manifest::Manifest> {
    let role = record.role_ref();
    let at = role.is_none().then(|| record.workspace.clone());
    read.entry((role, at))
        .or_insert_with_key(|(role, _)| {
            roles::try_resolve_manifest_in(&record.workspace, role.as_deref(), roles::Fetch::Never)
                .ok()
                .map(|resolved| resolved.manifest)
        })
        .as_ref()
}

/// A directory's entries, or none when it is not there yet. Every gc scan
/// wants the same "absent is empty" reading.
fn read_dir(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).map_or_else(|_| Vec::new(), |read| read.flatten().collect())
}

/// How much disk a tree holds. Apparent size, not blocks: a reflinked copy
/// shares its blocks with the image, so counting blocks would report a box
/// as free when deleting it really does give the space back once the image
/// goes too.
fn tree_bytes(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    read_dir(path)
        .iter()
        .map(|entry| tree_bytes(&entry.path()))
        .sum()
}
