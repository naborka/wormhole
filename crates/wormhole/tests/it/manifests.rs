//! The manifests this repository ships: the workspace's own and every
//! role's. Nothing else reads them until a box starts, so a mistake in one
//! only ever shows up as a box that will not run.

use std::path::PathBuf;

use wormhole_core::manifest;

use crate::common::repo_root;

fn shipped_manifests() -> Vec<PathBuf> {
    let root = repo_root();
    let mut found = vec![root.join("wormhole.toml")];
    for role in std::fs::read_dir(root.join("roles")).expect("roles directory") {
        let manifest = role.expect("role entry").path().join("wormhole.toml");
        if manifest.is_file() {
            found.push(manifest);
        }
    }
    assert!(found.len() > 1, "no role manifests were found to check");
    found.sort();
    found
}

/// Every recipe this repository ships, the starter included.
fn every_recipe() -> Vec<(PathBuf, manifest::Manifest)> {
    let mut paths = shipped_manifests();
    paths.push(repo_root().join("templates/wormhole.toml"));
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("manifest");
            let parsed =
                manifest::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (path, parsed)
        })
        .collect()
}

/// `base` brings the GNU tools agents and rtk pass flags to, procps for
/// codex's `ps -p`, zoneinfo, the CA store and libstdc++. Not diff.
#[test]
fn every_recipe_this_repo_ships_installs_base_and_diff() {
    for (path, recipe) in every_recipe() {
        for package in ["base", "diffutils"] {
            assert!(
                recipe.image.packages.iter().any(|p| p == package),
                "{} does not install `{package}`",
                path.display()
            );
        }
    }
}

/// The archive serves one day's repositories forever, so a recipe's
/// packages are the same on every machine. A live mirror moves under it.
#[test]
fn every_recipe_this_repo_ships_takes_its_packages_from_one_archived_day() {
    // The archive and Arch's own mirror of it serve the same days.
    const ARCHIVES: [&str; 2] = [
        "https://archive.archlinux.org/repos/",
        "https://umea.archive.pkgbuild.com/repos/",
    ];
    for (path, recipe) in every_recipe() {
        let days: std::collections::BTreeSet<&str> = recipe
            .image
            .package_sources
            .iter()
            .map(|source| {
                let day = ARCHIVES
                    .iter()
                    .find_map(|archive| source.strip_prefix(archive))
                    .and_then(|rest| rest.get(..10));
                day.unwrap_or_else(|| panic!("{}: {source} is no archived day", path.display()))
            })
            .collect();
        assert_eq!(days.len(), 1, "{}: {days:?}", path.display());
        assert!(
            !recipe.image.package_caches.is_empty(),
            "{}: the archive alone is too slow for a whole image; name a live mirror",
            path.display()
        );
    }
}

/// The build box maps one uid, so root there cannot `chown` to another, and
/// GNU tar as root restores the owner a tarball records.
#[test]
fn every_build_step_that_extracts_keeps_no_owner() {
    for path in shipped_manifests() {
        let text = std::fs::read_to_string(&path).expect("manifest");
        let parsed = manifest::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for step in parsed
            .image
            .build
            .iter()
            .filter(|step| step.contains("tar -x"))
        {
            assert!(
                step.contains("--no-same-owner"),
                "{} extracts without --no-same-owner: {step}",
                path.display()
            );
        }
    }
}

#[test]
fn no_shipped_manifest_carries_a_placeholder_digest() {
    for path in shipped_manifests() {
        let text = std::fs::read_to_string(&path).expect("manifest");
        assert!(
            !text.contains(&"0".repeat(64)),
            "{} has a placeholder digest",
            path.display()
        );
    }
}

#[test]
fn every_recipe_this_repo_ships_lets_the_box_commit() {
    for (path, recipe) in every_recipe() {
        assert!(
            recipe
                .access
                .writable
                .iter()
                .any(|p| p == wormhole_core::mount_plan::GIT),
            "{} does not list `.git` in `[access] writable`",
            path.display()
        );
    }
}

#[test]
fn shipped_roles_do_not_hardcode_host_ssh_grants() {
    for path in shipped_manifests() {
        let text = std::fs::read_to_string(&path).expect("manifest");
        let parsed = manifest::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            parsed.access.ssh.is_none(),
            "{} names an SSH grant; configure hosts through the panel or wormhole ssh",
            path.display()
        );
    }
}
