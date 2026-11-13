//! Where wormhole keeps things on the host. Pure layout decisions; the
//! binary supplies the data home and does the I/O.

use std::path::{Path, PathBuf};

/// The extracted tarball, untouched, under its own digest.
pub fn base_dir(data_home: &Path, sha256: &str) -> PathBuf {
    bases_dir(data_home).join(sha256)
}

pub fn artifact_file(data_home: &Path, sha256: &str) -> PathBuf {
    artifacts_dir(data_home).join(sha256)
}

pub fn artifacts_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/artifacts")
}

pub fn bases_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/bases")
}

pub fn images_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/images")
}

/// `recipe` is the recipe's digest.
pub fn image_dir(data_home: &Path, recipe: &str) -> PathBuf {
    images_dir(data_home).join(recipe)
}

/// Twelve: short enough to type, far past collision for the boxes one host holds.
const ID_LEN: usize = 12;

/// `ordinal` is which box in the workspace this is. Ordinal zero hashes the
/// path alone: the digest that homes made before boxes had ids are named by.
pub fn box_id(workspace: &Path, ordinal: u32) -> String {
    let path = workspace.display().to_string();
    let seed = match ordinal {
        0 => path,
        n => format!("{path}\0{n}"),
    };
    crate::sha256_hex(seed.as_bytes())[..ID_LEN].to_owned()
}

pub fn is_box_id(text: &str) -> bool {
    crate::is_lowercase_hex(text, ID_LEN)
}

pub fn box_key(workspace: &Path, id: &str) -> String {
    let name = workspace.file_name().map_or_else(
        || "workspace".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    format!("{name}-{id}")
}

/// The id a key ends in, if it ends in one. Lets an id name a box whose record cannot be read.
pub fn key_id(key: &str) -> Option<&str> {
    let id = key.rsplit_once('-')?.1;
    is_box_id(id).then_some(id)
}

pub fn home_dir(data_home: &Path, key: &str) -> PathBuf {
    data_home.join("wormhole/homes").join(key)
}

pub fn homes_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/homes")
}

/// Unset, empty and relative all take the default under `$HOME`, as the spec
/// says. A relative store would follow the working directory.
pub fn xdg_dir(value: Option<&Path>, home: &Path, home_suffix: &str) -> PathBuf {
    match value {
        Some(path) if path.is_absolute() => path.to_owned(),
        _ => home.join(home_suffix),
    }
}

/// The file whose `flock` is the box's claim. The kernel drops it when the
/// holder dies, so nothing stale is left. Beside the home, never inside it:
/// the home is the agent's to wipe.
pub fn lock_file(data_home: &Path, key: &str) -> PathBuf {
    locks_dir(data_home).join(format!("{key}.lock"))
}

/// Beside the lock and never in the home; see [`crate::home`].
pub fn record_file(data_home: &Path, key: &str) -> PathBuf {
    records_dir(data_home).join(format!("{key}.toml"))
}

pub fn records_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/records")
}

/// A lock's file stem is the key its home is named by.
pub fn locks_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/locks")
}

/// In config, not data: roles are written by hand. A fetched role keeps only
/// its pointer here; its checkout is data.
pub fn role_dir(config_home: &Path, name: &str) -> PathBuf {
    roles_dir(config_home).join(name)
}

pub fn roles_dir(config_home: &Path) -> PathBuf {
    config_home.join("wormhole/roles")
}

/// The person's own file, 0600, never a box's.
pub fn secrets_file(config_home: &Path) -> PathBuf {
    config_home.join("wormhole/secrets.toml")
}

/// Named by the commit, not by the role: two roles pinned to one commit
/// share one checkout and one approval.
pub fn checkout_dir(data_home: &Path, sha: &str) -> PathBuf {
    checkouts_dir(data_home).join(sha)
}

/// That a person read what a recipe on this machine grants and agreed
/// to it: this text, in this file. A changed byte has no approval, and
/// neither has the same text copied into a box's workspace.
pub fn recipe_approval(data_home: &Path, manifest: &Path, text: &str) -> PathBuf {
    let read = [manifest.as_os_str().as_encoded_bytes(), text.as_bytes()].join(&0);
    data_home
        .join("wormhole/approved")
        .join(crate::sha256_hex(&read))
}

/// Beside the checkout, never inside it: the checkout is the fetched repository byte for byte.
pub fn approval_file(data_home: &Path, sha: &str) -> PathBuf {
    checkouts_dir(data_home).join(format!("{sha}{APPROVED}"))
}

const APPROVED: &str = ".approved";

/// The commit a name in the checkouts directory belongs to: the checkout
/// itself, or the approval beside it.
#[must_use]
pub fn checkout_commit(name: &str) -> &str {
    name.strip_suffix(APPROVED).unwrap_or(name)
}

pub fn checkouts_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/checkouts")
}

/// One directory per running box.
pub fn boxes_dir(data_home: &Path) -> PathBuf {
    data_home.join("wormhole/boxes")
}

/// What one running box owns on the host: `box.toml` (the registry entry),
/// `env.toml` (the baked env) and `root` (the throwaway image copy). Named
/// by the pid of its `wormhole box`, removed when it exits.
pub fn box_dir(data_home: &Path, pid: u32) -> PathBuf {
    boxes_dir(data_home).join(pid.to_string())
}

/// Held by the box's `wormhole box` for its whole life: a registered box
/// whose lock is free is dead, whatever process took its pid since.
pub fn box_lock(box_dir: &Path) -> PathBuf {
    box_dir.join("lock")
}

pub fn baked_env(box_dir: &Path) -> PathBuf {
    box_dir.join("env.toml")
}

/// The file whose lock means "this process is building what `digest` names".
/// A build assembles one `.partial` directory per digest, so two builders
/// would write into each other's work.
pub fn build_lock(data_home: &Path, digest: &str) -> PathBuf {
    locks_dir(data_home).join(format!("{BUILD_LOCK_PREFIX}{digest}.lock"))
}

const BUILD_LOCK_PREFIX: &str = "build-";

/// Whether a lock file's stem is a build's claim rather than a box's. A
/// build is named by a full digest, a box key ends in a twelve-character
/// id, so a workspace called `build` cannot be mistaken for one.
pub fn is_build_lock(stem: &str) -> bool {
    stem.strip_prefix(BUILD_LOCK_PREFIX)
        .is_some_and(|digest| crate::is_lowercase_hex(digest, 64))
}

/// Where a directory is assembled before it is renamed into place.
pub fn partial(dir: &Path) -> PathBuf {
    let mut partial = dir.to_owned().into_os_string();
    partial.push(PARTIAL);
    PathBuf::from(partial)
}

pub const PARTIAL: &str = ".partial";

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    const WORKSPACE: &str = "/home/me/proj";

    fn key(ordinal: u32) -> String {
        let workspace = Path::new(WORKSPACE);
        box_key(workspace, &box_id(workspace, ordinal))
    }

    #[test]
    fn the_first_box_lands_on_the_name_a_kept_home_already_had() {
        let workspace = Path::new(WORKSPACE);
        let legacy = &crate::sha256_hex(WORKSPACE.as_bytes())[..12];
        assert_eq!(box_id(workspace, 0), legacy);
        assert_eq!(key(0), format!("proj-{legacy}"));
    }

    #[test]
    fn every_box_in_a_workspace_gets_its_own_id() {
        let workspace = Path::new(WORKSPACE);
        let ids: std::collections::BTreeSet<String> =
            (0..64).map(|n| box_id(workspace, n)).collect();
        assert_eq!(ids.len(), 64);
        assert!(ids.iter().all(|id| is_box_id(id)), "{ids:?}");
    }

    #[test]
    fn a_box_id_is_stable_so_a_box_can_be_started_again() {
        let workspace = Path::new(WORKSPACE);
        assert_eq!(box_id(workspace, 3), box_id(workspace, 3));
    }

    #[test]
    fn two_workspaces_with_the_same_basename_get_different_boxes() {
        assert_ne!(
            box_id(Path::new("/a/proj"), 0),
            box_id(Path::new("/b/proj"), 0)
        );
    }

    #[test]
    fn only_twelve_lowercase_hex_characters_can_name_a_box() {
        assert!(is_box_id("0123456789ab"));
        for bad in [
            "",
            "0123456789",
            "0123456789abc",
            "0123456789AB",
            "0123456789zz",
        ] {
            assert!(!is_box_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_home_is_named_by_the_workspace_basename_and_the_box_id() {
        let home = home_dir(Path::new("/data"), &key(0));
        assert!(
            home.starts_with("/data/wormhole/homes"),
            "{}",
            home.display()
        );
        let name = home.file_name().expect("name").to_string_lossy();
        let (basename, id) = name.split_once('-').expect("basename-id");
        assert_eq!(basename, "proj");
        assert!(is_box_id(id), "{id}");
    }

    #[test]
    fn two_boxes_in_one_workspace_never_share_a_home() {
        let data = Path::new("/data");
        assert_ne!(home_dir(data, &key(0)), home_dir(data, &key(1)));
    }

    #[test]
    fn a_workspace_without_a_basename_still_gets_a_home() {
        let root = Path::new("/");
        let home = home_dir(Path::new("/data"), &box_key(root, &box_id(root, 0)));
        assert!(
            home.file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("workspace-"),
            "{}",
            home.display()
        );
    }

    #[test]
    fn the_same_box_always_gets_the_same_lock() {
        let data = Path::new("/data");
        assert_eq!(lock_file(data, &key(0)), lock_file(data, &key(0)));
    }

    #[test]
    fn two_boxes_in_one_workspace_hold_separate_claims() {
        let data = Path::new("/data");
        assert_ne!(lock_file(data, &key(0)), lock_file(data, &key(1)));
    }

    #[test]
    fn a_lock_is_not_inside_the_home_it_guards() {
        let data = Path::new("/data");
        assert!(!lock_file(data, &key(0)).starts_with(home_dir(data, &key(0))));
    }

    #[test]
    fn the_lock_agrees_with_the_home_on_which_box_it_is() {
        let data = Path::new("/data");
        let home = home_dir(data, &key(0));
        let named = home.file_name().expect("name").to_string_lossy();
        assert_eq!(
            lock_file(data, &key(0)).file_name().expect("name"),
            std::ffi::OsStr::new(&format!("{named}.lock"))
        );
    }

    #[test]
    fn a_base_lives_under_its_tarball_digest() {
        assert_eq!(
            base_dir(Path::new("/home/me/.local/share"), DIGEST),
            PathBuf::from(format!("/home/me/.local/share/wormhole/bases/{DIGEST}"))
        );
    }

    #[test]
    fn an_artifact_lives_under_its_own_digest() {
        assert_eq!(
            artifact_file(Path::new("/data"), DIGEST),
            PathBuf::from(format!("/data/wormhole/artifacts/{DIGEST}"))
        );
    }

    #[test]
    fn an_image_lives_under_its_recipe_digest_not_the_tarballs() {
        let data_home = Path::new("/data");
        assert_ne!(image_dir(data_home, DIGEST), base_dir(data_home, DIGEST));
    }

    #[test]
    fn a_role_lives_in_config_under_its_name() {
        assert_eq!(
            role_dir(Path::new("/home/me/.config"), "architect"),
            PathBuf::from("/home/me/.config/wormhole/roles/architect")
        );
    }

    #[test]
    fn a_fetched_commit_lives_in_data_under_the_commit() {
        let data = Path::new("/data");
        let checkout = checkout_dir(data, DIGEST);
        assert_eq!(
            checkout,
            PathBuf::from(format!("/data/wormhole/checkouts/{DIGEST}"))
        );
        assert_ne!(checkout, checkout_dir(data, &DIGEST.replace('0', "1")));
    }

    #[test]
    fn an_approval_names_the_commit_and_sits_outside_the_checkout() {
        let data = Path::new("/data");
        let approval = approval_file(data, DIGEST);
        assert!(!approval.starts_with(checkout_dir(data, DIGEST)));
        assert_ne!(approval, approval_file(data, &DIGEST.replace('0', "1")));
    }

    #[test]
    fn a_box_lives_under_its_owning_pid() {
        assert_eq!(
            box_dir(Path::new("/data"), 4242),
            PathBuf::from("/data/wormhole/boxes/4242")
        );
    }

    #[test]
    fn a_build_claim_is_never_a_box_claim() {
        let data = Path::new("/data");
        assert_ne!(build_lock(data, DIGEST), lock_file(data, &key(0)));
        assert_ne!(
            build_lock(data, DIGEST),
            build_lock(data, &DIGEST.replace('0', "1"))
        );
    }

    #[test]
    fn a_partial_directory_cannot_be_mistaken_for_a_finished_one() {
        let dir = image_dir(Path::new("/data"), DIGEST);
        assert_ne!(partial(&dir), dir);
        assert!(partial(&dir).to_string_lossy().ends_with(".partial"));
    }

    #[test]
    fn only_an_absolute_xdg_directory_is_used() {
        let home = Path::new("/home/me");
        assert_eq!(
            xdg_dir(Some(Path::new("/data")), home, ".local/share"),
            PathBuf::from("/data")
        );
        for invalid in ["", "share", "./share"] {
            assert_eq!(
                xdg_dir(Some(Path::new(invalid)), home, ".local/share"),
                PathBuf::from("/home/me/.local/share"),
                "{invalid:?} is not an absolute path"
            );
        }
        assert_eq!(
            xdg_dir(None, home, ".config"),
            PathBuf::from("/home/me/.config")
        );
    }
}
