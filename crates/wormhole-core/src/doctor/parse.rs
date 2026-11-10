//! Pure parsing of the host files doctor probes read. The impl crate reads
//! the file; every decision about its content is made and tested here.

/// `/proc/sys/user/max_user_namespaces` content allows creating one.
pub fn max_user_namespaces_ok(content: &str) -> bool {
    content.trim().parse::<u64>().is_ok_and(|n| n > 0)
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
}
