//! Where a terminal's compiled description lives, on the host and in the
//! box. `TERM` is only a name and a box carries only the descriptions its
//! image ships, so the host's own is carried across to make the true name
//! resolve.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// `TERM` falls back to a name every image's ncurses carries. The others
/// carry the host's value or nothing.
pub const ENV_DEFAULTS: [(&str, &str); 4] = [
    ("TERM", "xterm-256color"),
    ("COLORTERM", ""),
    ("TERM_PROGRAM", ""),
    ("TERM_PROGRAM_VERSION", ""),
];

/// Relative to the box home. ncurses searches it before any system directory, untold.
const IN_BOX: &str = ".terminfo";

/// The compiled-in list ncurses falls back on, in its order.
const SYSTEM: [&str; 5] = [
    "/usr/share/terminfo",
    "/etc/terminfo",
    "/lib/terminfo",
    "/usr/lib/terminfo",
    "/usr/share/lib/terminfo",
];

/// ncurses's own order: `TERMINFO`, the user's own, `TERMINFO_DIRS`, the compiled-in list.
/// An empty `TERMINFO_DIRS` element means the compiled-in list.
pub fn search_roots(env: &BTreeMap<String, String>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add = |path: PathBuf| {
        if !roots.contains(&path) {
            roots.push(path);
        }
    };
    if let Some(one) = env.get("TERMINFO").filter(|value| !value.is_empty()) {
        add(PathBuf::from(one));
    }
    if let Some(home) = env.get("HOME").filter(|value| !value.is_empty()) {
        add(PathBuf::from(home).join(IN_BOX));
    }
    for entry in env
        .get("TERMINFO_DIRS")
        .map_or("", String::as_str)
        .split(':')
    {
        if entry.is_empty() {
            SYSTEM.iter().for_each(|path| add(PathBuf::from(path)));
        } else {
            add(PathBuf::from(entry));
        }
    }
    SYSTEM.iter().for_each(|path| add(PathBuf::from(path)));
    roots
}

/// Both paths ncurses may use under a root: a directory named by the first character, or by
/// its hex code on a case-insensitive filesystem. `None` for a name that could leave its
/// directory: the name is used as a path.
pub fn candidates(term: &str) -> Option<[PathBuf; 2]> {
    usable(term).then(|| {
        [
            PathBuf::from(&term[..1]).join(term),
            PathBuf::from(format!("{:x}", term.as_bytes()[0])).join(term),
        ]
    })
}

/// Where the box reads the description back, relative to its home.
pub fn seeded_at(term: &str) -> Option<PathBuf> {
    let [by_letter, _] = candidates(term)?;
    Some(PathBuf::from(IN_BOX).join(by_letter))
}

/// Stricter than ncurses, but every name in its database has this shape.
fn usable(term: &str) -> bool {
    term.len() <= 64
        && term
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && term
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'+' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_name_that_is_really_a_path_names_no_description() {
        for hostile in [
            "",
            ".",
            "..",
            "../../etc/passwd",
            "x/../../etc/passwd",
            "xterm/ghostty",
            "xterm ghostty",
            "xterm\nghostty",
            "xterm\0",
        ] {
            assert_eq!(candidates(hostile), None, "{hostile:?}");
            assert_eq!(seeded_at(hostile), None, "{hostile:?}");
        }
    }

    #[test]
    fn a_description_is_looked_for_by_letter_and_by_hex() {
        assert_eq!(
            candidates("xterm-ghostty"),
            Some([
                PathBuf::from("x/xterm-ghostty"),
                PathBuf::from("78/xterm-ghostty"),
            ])
        );
    }

    #[test]
    fn the_box_reads_it_back_from_its_own_home() {
        assert_eq!(
            seeded_at("xterm-ghostty"),
            Some(PathBuf::from(".terminfo/x/xterm-ghostty"))
        );
    }

    #[test]
    fn the_search_order_is_the_one_ncurses_uses() {
        let roots = search_roots(&env(&[
            ("TERMINFO", "/one"),
            ("HOME", "/home/me"),
            ("TERMINFO_DIRS", "/two"),
        ]));
        assert_eq!(
            &roots[..3],
            [
                PathBuf::from("/one"),
                PathBuf::from("/home/me/.terminfo"),
                PathBuf::from("/two"),
            ]
        );
        assert_eq!(
            roots.last(),
            Some(&PathBuf::from("/usr/share/lib/terminfo"))
        );
    }

    #[test]
    fn an_empty_element_stands_for_the_system_directories() {
        let roots = search_roots(&env(&[("TERMINFO_DIRS", "/first::/last")]));
        assert_eq!(roots.first(), Some(&PathBuf::from("/first")));
        assert!(roots.contains(&PathBuf::from("/usr/share/terminfo")));
        assert!(
            roots.iter().position(|r| r == &PathBuf::from("/last"))
                > roots
                    .iter()
                    .position(|r| r == &PathBuf::from("/usr/share/terminfo")),
            "{roots:?}"
        );
    }

    #[test]
    fn a_directory_named_twice_is_searched_once() {
        let roots = search_roots(&env(&[("TERMINFO", "/etc/terminfo")]));
        assert_eq!(
            roots
                .iter()
                .filter(|r| *r == &PathBuf::from("/etc/terminfo"))
                .count(),
            1,
            "{roots:?}"
        );
    }

    #[test]
    fn a_host_with_no_terminfo_variables_still_reads_the_system_list() {
        assert_eq!(
            search_roots(&BTreeMap::new()),
            SYSTEM.map(PathBuf::from).to_vec()
        );
    }
}
