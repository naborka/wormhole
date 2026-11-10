//! Carries the host's description of its terminal into the box home.
//!
//! `TERM` is only a name: a program looks its description up, and a box
//! holds only the descriptions its image ships. So the description
//! travels with the name, or the name does not travel. Where to read and
//! where to write is decided in `wormhole_core::terminfo`; this only
//! moves the bytes.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wormhole_core::terminfo;

use crate::confined::Confined;

/// Drops `TERM` when its description could not be carried, so the
/// fallback `box_env` names stands instead.
pub fn carried(mut host: BTreeMap<String, String>, home: &Confined) -> BTreeMap<String, String> {
    if carry(&host, home).is_none() {
        host.remove("TERM");
    }
    host
}

/// Returns the name the box can now look up, or `None` when nothing
/// could be carried.
pub fn carry(host: &BTreeMap<String, String>, home: &Confined) -> Option<String> {
    let term = host.get("TERM")?;
    let target = terminfo::seeded_at(term)?;
    let description = std::fs::read(found(host, term)?).ok()?;
    home.write(target, &description, 0o644).ok()?;
    Some(term.clone())
}

/// The first description of `term` in the places the host reads them.
fn found(host: &BTreeMap<String, String>, term: &str) -> Option<PathBuf> {
    let named = terminfo::candidates(term)?;
    for root in terminfo::search_roots(host) {
        for under in &named {
            let path = root.join(under);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::Path;

    use tempfile::TempDir;

    fn kept(home: &TempDir) -> Confined {
        Confined::beneath(home.path()).expect("opens")
    }

    fn scratch() -> TempDir {
        TempDir::new().expect("temporary directory")
    }

    /// One description, in a terminfo database rooted at `root`.
    fn describe(root: &Path, term: &str, body: &[u8]) {
        let entry = root.join(&term[..1]).join(term);
        std::fs::create_dir_all(entry.parent().expect("parent")).expect("database directory");
        std::fs::write(&entry, body).expect("description");
    }

    /// A host terminfo database holding one description, and the root to
    /// point `TERMINFO` at.
    fn host_database(term: &str, body: &[u8]) -> (TempDir, String) {
        let dir = scratch();
        describe(dir.path(), term, body);
        let root = dir.path().display().to_string();
        (dir, root)
    }

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn the_hosts_description_of_its_terminal_travels_into_the_box() {
        let body = b"\x1a\x01a terminal the image has never met";
        let (_host, root) = host_database("xterm-ghostty", body);
        let home = scratch();

        let carried = carry(
            &env(&[("TERM", "xterm-ghostty"), ("TERMINFO", &root)]),
            &kept(&home),
        );

        assert_eq!(carried.as_deref(), Some("xterm-ghostty"));
        assert_eq!(
            std::fs::read(home.path().join(".terminfo/x/xterm-ghostty")).expect("carried"),
            body,
            "a description that changed on the way is one the box cannot use"
        );
    }

    #[test]
    fn a_terminal_the_host_cannot_describe_is_not_named_to_the_box() {
        let (_host, root) = host_database("xterm-ghostty", b"x");
        let home = scratch();

        let carried = carry(
            &env(&[("TERM", "xterm-kitty"), ("TERMINFO", &root)]),
            &kept(&home),
        );

        assert_eq!(carried, None);
        assert!(
            !home.path().join(".terminfo").exists(),
            "nothing carried must leave nothing behind"
        );
    }

    #[test]
    fn a_host_that_names_no_terminal_carries_nothing() {
        let home = scratch();
        assert_eq!(carry(&BTreeMap::new(), &kept(&home)), None);
        assert!(!home.path().join(".terminfo").exists());
    }

    #[test]
    fn a_terminal_name_that_is_really_a_path_carries_nothing() {
        let (_host, root) = host_database("xterm-ghostty", b"x");
        let home = scratch();

        assert_eq!(
            carry(
                &env(&[("TERM", "x/../../etc/passwd"), ("TERMINFO", &root)]),
                &kept(&home)
            ),
            None
        );
        assert!(!home.path().join(".terminfo").exists());
    }

    #[test]
    fn a_second_start_in_another_terminal_carries_that_one_too() {
        let (_first, first) = host_database("xterm-ghostty", b"ghostty");
        let (_second, second) = host_database("xterm-kitty", b"kitty");
        let home = scratch();

        carry(
            &env(&[("TERM", "xterm-ghostty"), ("TERMINFO", &first)]),
            &kept(&home),
        );
        let carried = carry(
            &env(&[("TERM", "xterm-kitty"), ("TERMINFO", &second)]),
            &kept(&home),
        );

        assert_eq!(carried.as_deref(), Some("xterm-kitty"));
        assert_eq!(
            std::fs::read(home.path().join(".terminfo/x/xterm-kitty")).expect("carried"),
            b"kitty"
        );
    }

    #[test]
    fn a_description_the_user_compiled_for_themselves_travels_too() {
        let host_home = scratch();
        describe(
            &host_home.path().join(".terminfo"),
            "xterm-ghostty",
            b"mine",
        );
        let home = scratch();

        let carried = carry(
            &env(&[
                ("TERM", "xterm-ghostty"),
                ("HOME", &host_home.path().display().to_string()),
            ]),
            &kept(&home),
        );

        assert_eq!(carried.as_deref(), Some("xterm-ghostty"));
        assert_eq!(
            std::fs::read(home.path().join(".terminfo/x/xterm-ghostty")).expect("carried"),
            b"mine"
        );
    }

    #[test]
    fn the_environment_handed_on_names_the_terminal_only_once_it_resolves() {
        let (_host, root) = host_database("xterm-ghostty", b"ghostty");
        let home = scratch();

        let told = carried(
            env(&[("TERM", "xterm-ghostty"), ("TERMINFO", &root)]),
            &kept(&home),
        );
        assert_eq!(told.get("TERM").map(String::as_str), Some("xterm-ghostty"));

        let told = carried(
            env(&[("TERM", "xterm-kitty"), ("TERMINFO", &root)]),
            &kept(&home),
        );
        assert_eq!(
            told.get("TERM"),
            None,
            "a terminal with no description must not be named to the box"
        );
    }
}
