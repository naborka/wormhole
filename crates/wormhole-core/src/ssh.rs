//! A key lent to a box. Each box gets its own ssh-agent on the host, holding
//! the key under a destination constraint. The box sees only the agent's
//! socket: the key never enters it, and the agent signs only for the hosts
//! the role names, never for this machine.

pub const AUTH_SOCK: &str = "SSH_AUTH_SOCK";

/// Under `/run`, a tmpfs in every box.
pub const AGENT_IN_BOX: &str = "/run/wormhole-ssh-agent.sock";

/// The system-wide file ssh reads beside `~/.ssh/known_hosts`, so the box's
/// own `~/.ssh` stays the box's.
pub const KNOWN_HOSTS_IN_BOX: &str = "/etc/ssh/ssh_known_hosts";

/// A bare DNS name. `ssh-add -h` also reads `user@host` and `a>b` hop chains,
/// which would lend the key further than one host.
#[must_use]
pub fn is_plain_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with(['-', '.'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// In the foreground, so it dies with the start. `-P none`: the box may ask
/// an agent to load a PKCS#11 or FIDO library, and this one runs on the host.
#[must_use]
pub fn agent_args(socket: &str) -> Vec<String> {
    ["-D", "-P", "none", "-a", socket]
        .map(str::to_owned)
        .to_vec()
}

/// Destination constraints are checked against the host keys in
/// `known_hosts`, the same file the box verifies servers with.
#[must_use]
pub fn add_args(key: &str, hosts: &[String], known_hosts: &str) -> Vec<String> {
    let mut args = vec!["-q".to_owned(), "-H".to_owned(), known_hosts.to_owned()];
    for host in hosts {
        args.extend(["-h".to_owned(), host.clone()]);
    }
    args.extend(["--".to_owned(), key.to_owned()]);
    args
}

/// The host key lines of what `ssh-keygen -F` printed, without its
/// `# Host ... found` comments.
pub fn known_host_lines(found: &str) -> impl Iterator<Item = &str> {
    found
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_name_is_a_host() {
        for host in [
            "github.com",
            "gitlab.example.com",
            "git-1.corp",
            "localhost",
        ] {
            assert!(is_plain_host(host), "{host}");
        }
        for host in [
            "",
            "-oProxyCommand=x",
            ".github.com",
            "git@github.com",
            "jump>github.com",
            "[github.com]:22",
            "github.com x",
            "*.github.com",
        ] {
            assert!(!is_plain_host(host), "{host}");
        }
    }

    #[test]
    fn the_agent_loads_no_library_a_box_asks_for() {
        let args = agent_args("/x/s");
        assert!(args.windows(2).any(|pair| pair == ["-P", "none"]));
        assert!(args.windows(2).any(|pair| pair == ["-a", "/x/s"]));
    }

    #[test]
    fn the_key_is_added_for_each_host_and_after_the_options_end() {
        let hosts = ["github.com".to_owned(), "gitlab.example.com".to_owned()];
        assert_eq!(
            add_args("-key", &hosts, "/x/known"),
            [
                "-q",
                "-H",
                "/x/known",
                "-h",
                "github.com",
                "-h",
                "gitlab.example.com",
                "--",
                "-key"
            ]
        );
    }

    #[test]
    fn only_key_lines_are_taken_from_what_ssh_keygen_found() {
        let found = "# Host github.com found: line 3\n\
                     |1|c2FsdA==|aGFzaA== ssh-ed25519 AAAA\n\
                     \n\
                     github.com ecdsa-sha2-nistp256 BBBB\n";
        assert_eq!(
            known_host_lines(found).collect::<Vec<_>>(),
            [
                "|1|c2FsdA==|aGFzaA== ssh-ed25519 AAAA",
                "github.com ecdsa-sha2-nistp256 BBBB"
            ]
        );
    }
}
