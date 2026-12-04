//! `wormhole gc`: everything the data home holds, what can be proven
//! about each thing, and giving back what was asked for.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::records::{self, box_dir_pid, read_record, running_entry};
use crate::{data_home, disk, image, lock, roles, usage};
use wormhole_core::footprint::Footprint;
use wormhole_core::{gc, home, manifest, paths, recipe, registry, run};

pub(crate) fn gc_cmd(args: &[String]) -> ! {
    let sweep = run::parse_gc_args(args).unwrap_or_else(|e| usage(&e.to_string()));
    let data_home = data_home();
    let store = store_items(&data_home);
    // One plan for both: what the report describes is what gets removed.
    let plan = gc::plan(&store, sweep);
    print!("{}", gc::report(&store, sweep, &plan));
    let refused = if sweep.delete {
        give_back(&plan, true)
    } else {
        0
    };
    std::process::exit(i32::from(refused > 0));
}

pub(crate) fn store_items(data_home: &Path) -> gc::Store {
    let mut items = Vec::new();
    let mut footprint = Footprint::default();
    // Digests something still needs: the images running boxes use, and
    // what the recipes of kept boxes name.
    let mut referenced = BTreeSet::new();
    let mut running = BTreeMap::new();

    // Never reaped here: a reap in the middle of a scan renames the tree
    // this loop has just measured. `ps` and the panel reap.
    for entry in read_dir(&paths::boxes_dir(data_home)) {
        let path = entry.path();
        let verdict = match box_dir_pid(&path) {
            Some(pid) if records::running(&path, pid) => {
                // Under `rootfs = "readonly"` a running box's root is the
                // image itself, so its digest stays referenced.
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
            bytes: disk::own(&mut footprint, &path),
            path,
            verdict,
            guard: None,
        });
    }

    // A home is dead when nothing can start it again, which its record and
    // its recipe say together. A recipe names every digest the store keeps
    // for it, so the same reads decide what is unreferenced below.
    let mut keys = BTreeSet::new();
    // Homes this sweep cannot take: their records and claims stay with them.
    let mut kept = BTreeSet::new();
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
        keys.insert(key.clone());
        // An unreadable record is a recipe nobody could ask: the evidence
        // is incomplete.
        let Some(record) = record else {
            complete = false;
            kept.insert(key.clone());
            items.push(gc::Item {
                bytes: disk::own(&mut footprint, &path),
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
        // be read may reference an image: the evidence is incomplete.
        match read {
            _ if matches!(verdict, gc::Verdict::Dead(_)) => {}
            Some(manifest) => referenced.extend(recipe::referenced_digests(&manifest.image)),
            None => complete = false,
        }
        if !matches!(verdict, gc::Verdict::Dead(_)) {
            kept.insert(key.clone());
        }
        items.push(gc::Item {
            bytes: disk::own(&mut footprint, &path),
            verdict,
            path,
            guard,
        });
    }

    // A lock's or a record's file stem is the key of the home it belongs
    // to. Each goes only under the claim it names, so never under a start.
    for entry in read_dir(&paths::locks_dir(data_home)) {
        let path = entry.path();
        let Some(key) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        items.push(gc::Item {
            bytes: disk::own(&mut footprint, &path),
            verdict: gc::lock_verdict(key, &kept, lock::held(&path)),
            guard: Some(path.clone()),
            path,
        });
    }
    for entry in read_dir(&paths::records_dir(data_home)) {
        let path = entry.path();
        let Some(key) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        items.push(gc::Item {
            bytes: disk::own(&mut footprint, &path),
            verdict: gc::kept_verdict(key, &kept),
            guard: Some(paths::lock_file(data_home, key)),
            path,
        });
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
            // A tree still being assembled is its builder's, never
            // unreferenced.
            let (verdict, guard) = match name.strip_suffix(paths::PARTIAL) {
                Some(digest) => {
                    let claim = paths::build_lock(data_home, digest);
                    (gc::partial_verdict(lock::held(&claim), what), Some(claim))
                }
                None => (gc::built_verdict(name, &referenced, complete, what), None),
            };
            items.push(gc::Item {
                bytes: disk::own(&mut footprint, &path),
                verdict,
                path,
                guard,
            });
        }
    }

    // A box records its role by installed name or by the ref typed, so a
    // commit is needed while either points at it.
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
            bytes: disk::own(&mut footprint, &path),
            verdict,
            path,
            guard,
        });
    }

    items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
    gc::Store {
        items,
        shared: footprint.shared(),
    }
}

/// Returns how many items would not go. Quiet for the panel, which owns
/// its screen and reports there.
fn give_back(plan: &gc::Plan<'_>, loud: bool) -> usize {
    let mut refused = 0usize;
    for item in &plan.take {
        // Removed only under the claim that guards it: the scan read the
        // store a moment ago, and a box may have started since. What the
        // claim guarded is gone, so its file goes too.
        let removed = match &item.guard {
            None => image::remove(&item.path),
            Some(guard) => lock::try_lock(guard).and_then(|claim| match claim {
                Some(held) => {
                    image::remove(&item.path).and_then(|()| lock::unlink_held(&held, guard))
                }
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

pub(crate) fn sweep_store(data_home: &Path, unreferenced: bool) -> Result<(), String> {
    let sweep = gc::Sweep {
        delete: true,
        unreferenced,
    };
    let store = store_items(data_home);
    let plan = gc::plan(&store, sweep);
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

/// `None` when the recipe cannot be read: a role removed, a manifest since
/// made invalid. Each distinct recipe is read once.
///
/// Never the launch resolver: it may fetch a pinned commit and stop to
/// ask, and a listing must not reach the network or take the terminal.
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

/// An absent or unreadable directory reads as empty.
fn read_dir(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).map_or_else(|_| Vec::new(), |read| read.flatten().collect())
}
