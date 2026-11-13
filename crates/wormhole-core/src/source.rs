//! Where a role comes from when it is not a directory on this machine: a
//! git URL and the commit that is the pin. Pure decisions only: fetching
//! and every filesystem question belong to the binary.

use std::fmt;

/// Full length only: a short commit is ambiguous locally and refused by most servers on fetch.
const SHA_LEN: usize = 40;

/// Checked before the path rule: every remote form has a `/`, so it would
/// read as a directory. `http://` is absent on purpose: the commit id proves
/// the bytes, so plaintext buys nothing `https://` does not.
const SCHEMES: [&str; 5] = ["https://", "ssh://", "file://", "git@", "github:"];

const GITHUB: &str = "github:";

/// A role that lives in a git repository, pinned to one commit.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Anything `git fetch` accepts. Never carries the pin.
    pub url: String,
    /// Forty lowercase hex, always.
    pub sha: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SourceError {
    Unpinned(String),
    NotARepo(String),
    NotAnAddress(String),
    UnusableName(String),
    BadVersion(String),
    Unreadable(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::Unpinned(text) => write!(
                f,
                "{text} names no commit; a remote role is pinned, never followed: \
                 add @<40 hex characters>"
            ),
            SourceError::NotARepo(text) => {
                write!(f, "{text} is not owner/repo")
            }
            SourceError::NotAnAddress(text) => write!(
                f,
                "{text} is not a repository: use https://, ssh://, git@, file://, \
                 github: or an absolute path"
            ),
            SourceError::UnusableName(name) => {
                write!(f, "{}, so pass --as <name>", unusable_name(name))
            }
            SourceError::BadVersion(claim) => {
                write!(f, "this wormhole reads source version 1, not {claim}")
            }
            SourceError::Unreadable(why) => write!(f, "source.toml is not valid: {why}"),
        }
    }
}

fn is_remote_ref(text: &str) -> bool {
    SCHEMES.iter().any(|scheme| text.starts_with(scheme))
}

/// What reaches `git fetch` as a repository. Anything else could be read
/// as an option (`--upload-pack=…`) or a helper program (`ext::…`).
fn is_address(url: &str) -> bool {
    is_remote_ref(url) || url.starts_with('/')
}

/// What a role reference names, before anything on disk is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names<'a> {
    /// Pinned or not. An unpinned one is refused for having no commit, never looked for on disk.
    Repo(&'a str),
    Dir(&'a str),
    Installed(&'a str),
}

pub fn names(text: &str) -> Names<'_> {
    // A repository may be named by a bare path (a local mirror, a share):
    // only the pin tells it from a directory.
    if is_remote_ref(text) || pin_of(text).is_some() {
        Names::Repo(text)
    } else if text.contains('/') {
        Names::Dir(text)
    } else {
        Names::Installed(text)
    }
}

/// Split off the last `@`: an scp-style URL already contains one, and a commit cannot.
fn pin_of(text: &str) -> Option<(&str, &str)> {
    text.rsplit_once('@').filter(|(_, sha)| is_sha(sha))
}

pub fn dir_source(canonical: &std::path::Path) -> String {
    format!("{DIR}{}", canonical.display())
}

pub fn repo_source(url: &str) -> String {
    format!("{REPO}{url}")
}

/// The directory a local role's source names. `None` for a repository.
pub fn dir_of(source: &str) -> Option<&str> {
    source.strip_prefix(DIR)
}

/// Tagged, so a repository named by a bare path and a directory of that path are never one source.
const DIR: &str = "dir:";
const REPO: &str = "repo:";

pub fn is_source(text: &str) -> bool {
    text.starts_with(DIR) || text.starts_with(REPO)
}

/// A remote ref as typed: a URL or `github:owner/repo`, then `@` and the commit.
pub fn parse_ref(text: &str) -> Result<Source, SourceError> {
    let (address, sha) = pin_of(text).ok_or_else(|| SourceError::Unpinned(text.to_owned()))?;
    let url = expand(address)?;
    if !is_address(&url) {
        return Err(SourceError::NotAnAddress(url));
    }
    Ok(Source {
        url,
        sha: sha.to_owned(),
    })
}

fn expand(address: &str) -> Result<String, SourceError> {
    let Some(repo) = address.strip_prefix(GITHUB) else {
        return Ok(address.to_owned());
    };
    let ok = match repo.split_once('/') {
        Some((owner, name)) => {
            !owner.is_empty()
                && !name.is_empty()
                && !name.contains('/')
                && !repo.contains(char::is_whitespace)
        }
        None => false,
    };
    if !ok {
        return Err(SourceError::NotARepo(address.to_owned()));
    }
    Ok(format!("https://github.com/{repo}"))
}

/// Lowercase only: the checkout is named by this string, and two spellings would be two caches.
pub fn is_sha(text: &str) -> bool {
    crate::is_lowercase_hex(text, SHA_LEN)
}

/// The repository's own name, for a role installed without `--as`.
pub fn default_name(url: &str) -> Result<String, SourceError> {
    let tail = url
        .rsplit(['/', ':'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(".git");
    if !is_usable_name(tail) {
        return Err(SourceError::UnusableName(tail.to_owned()));
    }
    Ok(tail.to_owned())
}

pub fn unusable_name(name: &str) -> String {
    format!("{name:?} cannot name a role; names are letters, digits, - and _")
}

/// A name becomes a directory under the config home: what could climb out,
/// hide or name the current directory is refused.
pub fn is_usable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The file an installed remote role is: which repository, at which commit.
pub const POINTER: &str = "source.toml";

pub fn to_toml(source: &Source) -> Result<String, String> {
    let text = toml::to_string(source).map_err(|e| format!("cannot serialize a source: {e}"))?;
    Ok(format!("version = 1\n{text}"))
}

pub fn parse(text: &str) -> Result<Source, SourceError> {
    let unreadable = |e: toml::de::Error| SourceError::Unreadable(e.message().to_owned());
    let mut table: toml::Table = toml::from_str(text).map_err(unreadable)?;
    // Taken out before the body is read, so a pointer from an unknown version
    // says so instead of reporting an unknown field.
    let version = table
        .remove("version")
        .ok_or_else(|| SourceError::Unreadable("missing field `version`".to_owned()))?;
    if version != toml::Value::Integer(1) {
        return Err(SourceError::BadVersion(version.to_string()));
    }
    let source: Source = toml::Value::Table(table).try_into().map_err(unreadable)?;
    // A pointer is hand-editable: a `sha` that is really a branch name would float the role.
    if !is_sha(&source.sha) {
        return Err(SourceError::Unpinned(source.sha));
    }
    if !is_address(&source.url) {
        return Err(SourceError::NotAnAddress(source.url));
    }
    Ok(source)
}

/// What a directory under `roles/` turns out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleKind {
    /// A pointer at the commit that holds the recipe.
    Pinned,
    /// The recipe itself, written by hand.
    Written,
    /// Neither: not a role.
    Absent,
}

/// A pointer wins over a manifest: it is what wormhole was told to use.
pub fn role_kind(has_manifest: bool, has_pointer: bool) -> RoleKind {
    match (has_pointer, has_manifest) {
        (true, _) => RoleKind::Pinned,
        (false, true) => RoleKind::Written,
        (false, false) => RoleKind::Absent,
    }
}

/// What a pinned role still needs before a box starts. A launch never
/// fetches and never asks: it refuses and names `role add`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// Fetched and approved.
    Nothing,
    /// The pin names a checkout this host does not hold.
    Checkout,
    /// Fetched, but not approved.
    Approval,
}

/// A missing checkout is reported first: what is not there cannot be approved.
pub fn missing(checkout: bool, approved: bool) -> Missing {
    match (checkout, approved) {
        (false, _) => Missing::Checkout,
        (true, false) => Missing::Approval,
        (true, true) => Missing::Nothing,
    }
}

impl Missing {
    /// As a `role list` column.
    pub fn state(self) -> &'static str {
        match self {
            Missing::Nothing => "ready",
            Missing::Checkout => "needs `role add` to fetch",
            Missing::Approval => "needs `role add` to approve",
        }
    }

    pub fn refusal(self, name: &str, source: &Source) -> Option<String> {
        if self == Missing::Nothing {
            return None;
        }
        let add = format!(
            "wormhole role add {}@{} --as {name}",
            source.url, source.sha
        );
        match self {
            Missing::Nothing => None,
            Missing::Checkout => Some(format!(
                "role {name} is pinned to {} of {}, which this host has not fetched; \
                 `{add}` fetches it",
                short(&source.sha),
                source.url
            )),
            Missing::Approval => Some(format!(
                "role {name} is fetched but not approved; \
                 `{add}` shows what it runs and asks"
            )),
        }
    }
}

/// `beside`: a role sits in the current folder under this name. A bare word
/// is never read as a path.
pub fn no_such_role(role: &str, roles_dir: &str, beside: bool) -> String {
    let mut said = format!("no role {role} in {roles_dir}");
    if beside {
        said.push_str(&format!(
            "\n  there is a role at ./{role} — start it with `--role ./{role}`, \
             or name it with `wormhole role add ./{role}`"
        ));
    } else {
        said.push_str("; `wormhole role add` installs one from a directory or a repository");
    }
    said
}

pub fn describe(source: &Source) -> String {
    format!("{} at {}", source.url, short(&source.sha))
}

/// Clamped, not sliced: a message must never be what panics.
pub fn short(sha: &str) -> &str {
    &sha[..12.min(sha.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e";

    #[test]
    fn a_url_and_a_commit_are_what_a_remote_role_is() {
        assert_eq!(
            parse_ref(&format!("https://github.com/you/alphaca-java@{SHA}")),
            Ok(Source {
                url: "https://github.com/you/alphaca-java".to_owned(),
                sha: SHA.to_owned(),
            })
        );
    }

    #[test]
    fn the_github_shorthand_expands_to_the_url_it_stands_for() {
        assert_eq!(
            parse_ref(&format!("github:you/alphaca-java@{SHA}")).map(|s| s.url),
            Ok("https://github.com/you/alphaca-java".to_owned())
        );
    }

    #[test]
    fn the_pin_is_split_off_the_last_at_so_an_scp_url_survives() {
        assert_eq!(
            parse_ref(&format!("git@github.com:you/role.git@{SHA}")),
            Ok(Source {
                url: "git@github.com:you/role.git".to_owned(),
                sha: SHA.to_owned(),
            })
        );
    }

    #[test]
    fn a_ref_that_names_no_commit_is_refused_not_floated() {
        for unpinned in [
            "github:you/role",
            "https://github.com/you/role",
            "git@github.com:you/role.git",
            // A branch where a commit belongs.
            "github:you/role@main",
            // Short: ambiguous locally, refused by the server anyway.
            "github:you/role@1b2c3d4",
        ] {
            assert!(
                matches!(parse_ref(unpinned), Err(SourceError::Unpinned(_))),
                "{unpinned}"
            );
        }
    }

    #[test]
    fn a_commit_is_lowercase_hex_at_full_length() {
        assert!(is_sha(SHA));
        assert!(!is_sha(&SHA.to_uppercase()));
        assert!(!is_sha(&SHA[..39]));
        assert!(!is_sha(&format!("{SHA}0")));
        assert!(!is_sha(""));
        assert!(!is_sha(&"g".repeat(40)));
    }

    #[test]
    fn the_shorthand_wants_exactly_owner_and_repo() {
        for bad in [
            "github:role",
            "github:/role",
            "github:you/",
            "github:you/roles/inner",
            "github:you /role",
        ] {
            assert!(
                matches!(
                    parse_ref(&format!("{bad}@{SHA}")),
                    Err(SourceError::NotARepo(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_remote_ref_is_told_apart_before_anything_looks_like_a_path() {
        for remote in [
            "https://github.com/you/role",
            "ssh://git@host/you/role",
            "file:///srv/mirrors/role",
            "git@github.com:you/role.git",
            "github:you/role",
        ] {
            assert!(is_remote_ref(remote), "{remote}");
        }
        for local in ["alphaca", "./roles/alphaca", "/abs/role", "../up"] {
            assert!(!is_remote_ref(local), "{local}");
        }
    }

    #[test]
    fn a_reference_names_a_repository_a_directory_or_an_installed_name() {
        for repo in [
            format!("/srv/mirrors/role@{SHA}"),
            format!("github:you/role@{SHA}"),
            // Unpinned, but a transport: refused for having no commit, not looked for on disk.
            "github:you/role".to_owned(),
            "https://host/you/role".to_owned(),
        ] {
            assert_eq!(names(&repo), Names::Repo(&repo), "{repo}");
        }
        for dir in [
            "./roles/alphaca",
            "/home/me/roles/alphaca",
            // A directory whose name happens to contain an `@`.
            "./roles/user@host",
        ] {
            assert_eq!(names(dir), Names::Dir(dir), "{dir}");
        }
        for installed in ["alphaca", "alphaca-java", "r2"] {
            assert_eq!(names(installed), Names::Installed(installed), "{installed}");
        }
    }

    #[test]
    fn the_two_kinds_of_source_cannot_collide() {
        let path = std::path::Path::new("/srv/roles/alphaca");
        assert_ne!(dir_source(path), repo_source("/srv/roles/alphaca"));
        assert_eq!(dir_source(path), "dir:/srv/roles/alphaca");
        assert_eq!(repo_source("/srv/roles/alphaca"), "repo:/srv/roles/alphaca");
    }

    #[test]
    fn a_name_that_misses_points_at_the_role_beside_it() {
        let beside = no_such_role("alphaca", "/c/roles", true);
        assert!(beside.contains("./alphaca"), "{beside}");
        assert!(beside.contains("role add"), "{beside}");

        let nothing = no_such_role("alphaca", "/c/roles", false);
        assert!(nothing.contains("/c/roles"), "{nothing}");
        assert!(!nothing.contains("./alphaca"), "{nothing}");
        assert!(nothing.contains("role add"), "{nothing}");
    }

    #[test]
    fn a_pin_is_described_the_same_way_wherever_it_is_shown() {
        let source = Source {
            url: "https://github.com/you/role".to_owned(),
            sha: SHA.to_owned(),
        };
        assert_eq!(
            describe(&source),
            format!("https://github.com/you/role at {}", short(SHA))
        );
    }

    #[test]
    fn a_role_is_named_by_the_repository_it_came_from() {
        for (url, name) in [
            ("https://github.com/you/alphaca-java", "alphaca-java"),
            ("https://github.com/you/alphaca-java.git", "alphaca-java"),
            ("git@github.com:you/role.git", "role"),
            ("ssh://git@host/a/b/deep_role", "deep_role"),
        ] {
            assert_eq!(default_name(url).as_deref(), Ok(name), "{url}");
        }
    }

    #[test]
    fn a_name_that_could_escape_the_config_directory_is_refused() {
        for bad in ["", ".", "..", ".hidden", "a/b", "a b", "a:b", "a\0b"] {
            assert!(!is_usable_name(bad), "{bad:?}");
        }
        for good in ["alphaca", "alphaca-java", "geohod_engineer", "r2"] {
            assert!(is_usable_name(good), "{good}");
        }
        assert!(matches!(
            default_name("https://host/you/.git"),
            Err(SourceError::UnusableName(_))
        ));
    }

    #[test]
    fn a_pointer_survives_the_round_trip() {
        let source = Source {
            url: "https://github.com/you/role".to_owned(),
            sha: SHA.to_owned(),
        };
        let text = to_toml(&source).expect("serializes");
        assert!(text.contains("version = 1"), "{text}");
        assert_eq!(parse(&text), Ok(source));
    }

    #[test]
    fn an_address_git_could_take_for_an_option_or_a_command_is_refused() {
        for bad in [
            "--upload-pack=touch x;: /x",
            "-c",
            "ext::sh -c touch% x",
            "relative/mirror",
        ] {
            assert!(
                matches!(
                    parse_ref(&format!("{bad}@{SHA}")),
                    Err(SourceError::NotAnAddress(_))
                ),
                "{bad}"
            );
            let pointer = format!("version = 1\nurl = \"{bad}\"\nsha = \"{SHA}\"\n");
            assert!(
                matches!(parse(&pointer), Err(SourceError::NotAnAddress(_))),
                "{bad}"
            );
        }
        assert!(parse_ref(&format!("/srv/mirrors/role@{SHA}")).is_ok());
    }

    #[test]
    fn a_hand_edited_pointer_that_floats_is_refused() {
        let text = "version = 1\nurl = \"https://h/r\"\nsha = \"main\"\n";
        assert!(matches!(parse(text), Err(SourceError::Unpinned(_))));
    }

    #[test]
    fn a_pointer_from_another_version_says_so_instead_of_guessing() {
        let text = format!("version = 2\nurl = \"https://h/r\"\nsha = \"{SHA}\"\n");
        assert!(matches!(parse(&text), Err(SourceError::BadVersion(_))));
    }

    #[test]
    fn an_unreadable_pointer_is_an_error_not_a_panic() {
        for bad in ["", "{", "url = \"https://h/r\"\n", "version = 1\n"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_role_directory_is_a_pointer_a_recipe_or_not_a_role() {
        assert_eq!(role_kind(false, true), RoleKind::Pinned);
        assert_eq!(role_kind(true, false), RoleKind::Written);
        assert_eq!(role_kind(false, false), RoleKind::Absent);
        // `role add` cannot produce both; the pointer decides.
        assert_eq!(role_kind(true, true), RoleKind::Pinned);
    }

    #[test]
    fn a_pin_is_ready_only_when_it_is_both_fetched_and_approved() {
        assert_eq!(missing(true, true), Missing::Nothing);
        assert_eq!(missing(true, false), Missing::Approval);
        assert_eq!(missing(false, false), Missing::Checkout);
        // Approved with nothing fetched is still nothing to run.
        assert_eq!(missing(false, true), Missing::Checkout);
    }

    #[test]
    fn every_state_a_listing_shows_names_what_it_still_needs() {
        assert_eq!(Missing::Nothing.state(), "ready");
        for missing in [Missing::Checkout, Missing::Approval] {
            assert!(missing.state().contains("role add"), "{missing:?}");
        }
    }

    #[test]
    fn a_refusal_names_the_command_that_fixes_it() {
        let source = Source {
            url: "https://github.com/you/role".to_owned(),
            sha: SHA.to_owned(),
        };
        assert_eq!(Missing::Nothing.refusal("role", &source), None);
        for missing in [Missing::Checkout, Missing::Approval] {
            let refusal = missing.refusal("role", &source).expect("a refusal");
            assert!(refusal.contains("wormhole role add"), "{refusal}");
            assert!(refusal.contains(SHA), "{refusal}");
            assert!(refusal.contains("--as role"), "{refusal}");
        }
    }
}
