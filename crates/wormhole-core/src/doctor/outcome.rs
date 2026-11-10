//! One constructor per probe: facts in, judged `Outcome` out. The impl
//! crate gathers the facts and never writes a message or picks a
//! severity — required probes fail here, informational ones inform here.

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

/// A start resolves every path in a tree the agent owns through
/// `openat2`, so a kernel without it cannot start a box safely.
pub fn confined_paths(open: Result<(), String>) -> Outcome {
    match open {
        Ok(()) => Outcome::Pass,
        Err(e) => Outcome::Fail(format!(
            "openat2 is unavailable ({e}); wormhole needs Linux 5.6 or later"
        )),
    }
}

/// Informational: only `[limits]` needs a delegated cgroup hierarchy, and a
/// start that asks for a limit it cannot apply already refuses loudly. A
/// box with no `[limits]` runs without it, so its absence is not a reason
/// the host cannot run wormhole.
pub fn cgroup_delegation(content: &str) -> Outcome {
    let missing = parse::missing_cgroup_controllers(content);
    if missing.is_empty() {
        Outcome::Pass
    } else {
        Outcome::Info(format!(
            "controllers not delegated: {}; needed only for [limits]",
            missing.join(", ")
        ))
    }
}

/// `copied` is whether `cp --reflink=always` succeeded where images are
/// kept; `Err` is a failure to run the experiment at all. Informational
/// either way: without reflink a box still starts, from a full copy.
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

    /// Only `[limits]` needs delegation, and a start that cannot apply a
    /// limit refuses on its own, so the missing controllers inform here.
    #[test]
    fn cgroup_delegation_informs_because_only_limits_need_it() {
        assert_eq!(
            cgroup_delegation("cpuset cpu io memory pids\n"),
            Outcome::Pass
        );
        assert!(matches!(
            cgroup_delegation("cpuset io memory\n"),
            Outcome::Info(_)
        ));
    }

    #[test]
    fn reflink_is_informational_in_every_branch() {
        assert_eq!(reflink(Ok(true)), Outcome::Pass);
        assert!(matches!(reflink(Ok(false)), Outcome::Info(_)));
        assert!(matches!(reflink(Err("no cp".to_owned())), Outcome::Info(_)));
    }
}
