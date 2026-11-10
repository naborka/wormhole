//! Pure parsing of the host files doctor probes read. The impl crate reads
//! the file; every decision about its content is made and tested here.

/// `/proc/sys/user/max_user_namespaces` content allows creating one.
pub fn max_user_namespaces_ok(content: &str) -> bool {
    content.trim().parse::<u64>().is_ok_and(|n| n > 0)
}

/// A delegated `cgroup.controllers` file grants everything wormhole limits.
pub fn missing_cgroup_controllers(content: &str) -> Vec<&'static str> {
    const NEEDED: [&str; 3] = ["cpu", "memory", "pids"];
    let present: Vec<&str> = content.split_whitespace().collect();
    NEEDED
        .into_iter()
        .filter(|c| !present.contains(c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_user_namespaces_positive_ok_zero_and_garbage_not() {
        assert!(max_user_namespaces_ok("63414\n"));
        assert!(!max_user_namespaces_ok("0\n"));
        assert!(!max_user_namespaces_ok(""));
        assert!(!max_user_namespaces_ok("not-a-number\n"));
    }

    #[test]
    fn cgroup_controllers_reports_what_is_missing() {
        assert!(missing_cgroup_controllers("cpuset cpu io memory pids\n").is_empty());
        assert_eq!(
            missing_cgroup_controllers("cpuset io memory\n"),
            vec!["cpu", "pids"]
        );
        assert_eq!(
            missing_cgroup_controllers(""),
            vec!["cpu", "memory", "pids"]
        );
    }
}
