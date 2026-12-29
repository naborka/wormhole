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

/// Host-side SSH defaults and custom host entries, never a box's.
pub fn ssh_file(config_home: &Path) -> PathBuf {
    config_home.join("wormhole/ssh.toml")
}

/// Named by the commit, not by the role: two roles pinned to one commit
/// share one checkout and one approval.
pub fn checkout_dir(data_home: &Path, sha: &str) -> PathBuf {
    checkouts_dir(data_home).join(sha)
}

/// That a person read one file of a recipe and agreed to it: its bytes,
/// at this path. A changed byte has no approval, and neither has the same
/// bytes copied into another folder.
pub fn file_approval(data_home: &Path, file: &Path, content: &[u8]) -> PathBuf {
    let mut read = file.as_os_str().as_encoded_bytes().to_vec();
    read.push(0);
    read.extend_from_slice(content);
    data_home
        .join("wormhole/approved")
        .join(crate::sha256_hex(&read))
}

/// The manifest's own text, approved by its place and bytes.
pub fn recipe_approval(data_home: &Path, manifest: &Path, text: &str) -> PathBuf {
    file_approval(data_home, manifest, text.as_bytes())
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

/// Host-side control socket for live updates to a running box. Never mounted in the box.
pub fn box_ctl(box_dir: &Path) -> PathBuf {
    box_dir.join("ctl.sock")
}

/// Host-side directory bind-mounted read-only at `/run/wormhole-ssh` inside the box.
pub fn box_ssh_dir(box_dir: &Path) -> PathBuf {
    box_dir.join("ssh")
}

/// The file whose lock means "this process is building what `digest` names".
/// A build assembles one `.partial` directory per digest, so two builders
/// would write into each other's work.
pub fn build_lock(data_home: &Path, digest: &str) -> PathBuf {
    locks_dir(data_home).join(format!("{BUILD_LOCK_PREFIX}{digest}.lock"))
}

const BUILD_LOCK_PREFIX: &str = "build-";

/// Whether a lock file's stem is a build's claim rather than a box's. A
/// build is named by a full digest, or a checkout by its commit; a box key
/// ends in a twelve-character id, so a workspace called `build` cannot be
/// mistaken for one.
pub fn is_build_lock(stem: &str) -> bool {
    stem.strip_prefix(BUILD_LOCK_PREFIX)
        .is_some_and(|digest| crate::is_lowercase_hex(digest, 64) || crate::source::is_sha(digest))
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
    fn every_box_in_a_workspace_gets_its_own_id_home_and_claim() {
        use std::collections::BTreeSet;
        let workspace = Path::new(WORKSPACE);
        let data = Path::new("/data");
        let ids: BTreeSet<String> = (0..64).map(|n| box_id(workspace, n)).collect();
        let homes: BTreeSet<PathBuf> = (0..64).map(|n| home_dir(data, &key(n))).collect();
        let locks: BTreeSet<PathBuf> = (0..64).map(|n| lock_file(data, &key(n))).collect();
        assert_eq!(ids.len(), 64, "ids");
        assert_eq!(homes.len(), 64, "homes");
        assert_eq!(locks.len(), 64, "claims");
        assert!(ids.iter().all(|id| is_box_id(id)), "{ids:?}");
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
    fn everything_lives_where_earlier_versions_put_it() {
        let data = Path::new("/data");
        let other = DIGEST.replace('0', "1");
        let id = box_id(Path::new(WORKSPACE), 0);
        for (case, got, want) in [
            (
                "a base lives under its tarball digest",
                base_dir(Path::new("/home/me/.local/share"), DIGEST),
                format!("/home/me/.local/share/wormhole/bases/{DIGEST}"),
            ),
            (
                "an artifact lives under its own digest",
                artifact_file(data, DIGEST),
                format!("/data/wormhole/artifacts/{DIGEST}"),
            ),
            (
                "an image lives under its recipe digest, apart from the tarball's",
                image_dir(data, DIGEST),
                format!("/data/wormhole/images/{DIGEST}"),
            ),
            (
                "a role lives in config under its name",
                role_dir(Path::new("/home/me/.config"), "architect"),
                "/home/me/.config/wormhole/roles/architect".to_owned(),
            ),
            (
                "a fetched commit lives in data under the commit",
                checkout_dir(data, DIGEST),
                format!("/data/wormhole/checkouts/{DIGEST}"),
            ),
            (
                "another commit is another checkout",
                checkout_dir(data, &other),
                format!("/data/wormhole/checkouts/{other}"),
            ),
            (
                "a box lives under its owning pid",
                box_dir(data, 4242),
                "/data/wormhole/boxes/4242".to_owned(),
            ),
            (
                "a home is named by the workspace basename and the box id",
                home_dir(data, &key(0)),
                format!("/data/wormhole/homes/proj-{id}"),
            ),
        ] {
            assert_eq!(got, PathBuf::from(want), "{case}");
        }
    }

    #[test]
    fn an_approval_names_the_commit_and_sits_outside_the_checkout() {
        let data = Path::new("/data");
        let approval = approval_file(data, DIGEST);
        assert!(!approval.starts_with(checkout_dir(data, DIGEST)));
        assert_ne!(approval, approval_file(data, &DIGEST.replace('0', "1")));
    }

    /// The store scan judges a lock by its file stem; see `crate::gc::lock_verdict`.
    #[test]
    fn a_build_claim_reads_back_as_a_build_and_a_box_claim_never_does() {
        let data = Path::new("/data");
        let stem = |lock: PathBuf| {
            let stem = lock.file_stem().expect("a lock file has a stem");
            stem.to_string_lossy().into_owned()
        };
        let build = Path::new("/home/me/build");
        assert!(
            is_build_lock(&stem(build_lock(data, DIGEST))),
            "a build's claim"
        );
        assert!(
            is_build_lock(&stem(build_lock(data, &"ab".repeat(20)))),
            "a checkout's claim, named by its commit"
        );
        assert!(
            !is_build_lock(&stem(lock_file(data, &box_key(build, &box_id(build, 0))))),
            "the claim of a box whose workspace is called build"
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
