//! One constructor per probe: facts in, judged `Outcome` out. Severity and
//! message are chosen here, never in the impl crate.

use super::Outcome;
use super::parse;

pub fn userns(unshare: Result<(), String>) -> Outcome {
    match unshare {
        Ok(()) => Outcome::Pass,
        Err(e) => Outcome::Fail(format!("unshare(CLONE_NEWUSER) failed: {e}")),
    }
}

pub fn max_user_namespaces(content: &str) -> Outcome {
    if parse::max_user_namespaces_ok(content) {
        Outcome::Pass
    } else {
        Outcome::Fail(format!(
            "/proc/sys/user/max_user_namespaces is {}",
            content.trim()
        ))
    }
}

/// A start resolves paths in agent-owned trees through `openat2`; without it no box starts safely.
pub fn confined_paths(open: Result<(), String>) -> Outcome {
    match open {
        Ok(()) => Outcome::Pass,
        Err(e) => Outcome::Fail(format!(
            "openat2 is unavailable ({e}); wormhole needs Linux 5.6 or later"
        )),
    }
}

/// `made`: whether a limited scope could be made right now.
pub fn limits(made: Result<(), String>) -> Outcome {
    match made {
        Ok(()) => Outcome::Pass,
        Err(e) => Outcome::Info(format!(
            "no limited systemd scope could be made ({e}); needed only for [limits]"
        )),
    }
}

/// `copied`: whether `cp --reflink=always` worked where images are kept.
/// `Err`: the probe could not run.
/// Said by `doctor` and by a start that needs it.
pub const NO_PASTA: &str = "pasta is not installed, and a box's own network runs through it: \
                            install passt, or set [access] network = \"host\"";

/// The default network runs through it, so its absence blocks.
pub fn pasta(found: bool) -> Outcome {
    if found {
        Outcome::Pass
    } else {
        Outcome::Fail(NO_PASTA.to_owned())
    }
}

/// A start that cannot scope fails the same way, so an error blocks.
pub fn landlock(scoped: Result<bool, String>) -> Outcome {
    match scoped {
        Ok(true) => Outcome::Pass,
        Ok(false) => Outcome::Info(
            "not enforced, so a box can reach this machine's abstract sockets (X11, D-Bus); \
             Linux 6.12 closes that"
                .to_owned(),
        ),
        Err(e) => Outcome::Fail(e),
    }
}

pub fn reflink(copied: Result<bool, String>) -> Outcome {
    match copied {
        Ok(true) => Outcome::Pass,
        Ok(false) => Outcome::Info(
            "this filesystem does not support reflink; every box start copies its whole image"
                .to_owned(),
        ),
        Err(e) => Outcome::Info(format!("probe could not run: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err() -> Result<(), String> {
        Err("EPERM".to_owned())
    }

    #[test]
    fn userns_judges_unshare_result() {
        assert_eq!(userns(Ok(())), Outcome::Pass);
        assert_eq!(
            userns(err()),
            Outcome::Fail("unshare(CLONE_NEWUSER) failed: EPERM".to_owned())
        );
    }

    #[test]
    fn max_user_namespaces_names_the_bad_value() {
        assert_eq!(max_user_namespaces("63414\n"), Outcome::Pass);
        assert_eq!(
            max_user_namespaces("0\n"),
            Outcome::Fail("/proc/sys/user/max_user_namespaces is 0".to_owned())
        );
    }

    #[test]
    fn a_kernel_without_openat2_cannot_run_wormhole() {
        assert_eq!(confined_paths(Ok(())), Outcome::Pass);
        assert!(matches!(confined_paths(err()), Outcome::Fail(_)));
    }

    #[test]
    fn a_host_that_cannot_limit_a_box_can_still_run_one() {
        assert_eq!(limits(Ok(())), Outcome::Pass);
        assert!(matches!(limits(err()), Outcome::Info(_)));
    }

    #[test]
    fn a_kernel_without_landlock_scopes_still_runs_boxes() {
        assert_eq!(landlock(Ok(true)), Outcome::Pass);
        assert!(matches!(landlock(Ok(false)), Outcome::Info(_)));
        assert!(matches!(
            landlock(Err("EPERM".to_owned())),
            Outcome::Fail(_)
        ));
    }

    #[test]
    fn without_pasta_a_box_with_its_own_network_cannot_start() {
        assert_eq!(pasta(true), Outcome::Pass);
        let Outcome::Fail(why) = pasta(false) else {
            panic!("a missing pasta must block");
        };
        assert!(
            why.contains("passt") && why.contains("network = \"host\""),
            "{why}"
        );
    }

    #[test]
    fn reflink_is_informational_in_every_branch() {
        assert_eq!(reflink(Ok(true)), Outcome::Pass);
        assert!(matches!(reflink(Ok(false)), Outcome::Info(_)));
        assert!(matches!(reflink(Err("no cp".to_owned())), Outcome::Info(_)));
    }
}
