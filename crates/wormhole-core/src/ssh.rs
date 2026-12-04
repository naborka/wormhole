//! SSH keys lent to a box. Each box with granted hosts runs its own
//! ssh-agent on the host, holding keys under destination constraints.
//! Private keys never enter the box; only the agent socket, public keys,
//! verified host keys and a sanitized config drop-in do.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fmt::Write as _;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

pub const AUTH_SOCK: &str = "SSH_AUTH_SOCK";

/// Read-only directory bind-mounted from the host `box_dir/ssh`.
pub const DIR_IN_BOX: &str = "/run/wormhole-ssh";

/// Agent socket inside [`DIR_IN_BOX`].
pub const AGENT_IN_BOX: &str = "/run/wormhole-ssh/agent.sock";

/// Generated SSH config inside [`DIR_IN_BOX`].
pub const CONFIG_IN_BOX: &str = "/run/wormhole-ssh/config";

/// Known hosts file inside [`DIR_IN_BOX`].
pub const KNOWN_HOSTS_IN_DIR: &str = "/run/wormhole-ssh/known_hosts";

/// Relative symlink target from `/etc/ssh/ssh_known_hosts` to [`KNOWN_HOSTS_IN_DIR`].
pub const KNOWN_HOSTS_LINK_TARGET: &str = "../../run/wormhole-ssh/known_hosts";

/// System-wide known_hosts path in the box. Symlinked to [`KNOWN_HOSTS_IN_DIR`]
/// so atomic host updates are immediately visible inside running boxes.
pub const KNOWN_HOSTS_IN_BOX: &str = "/etc/ssh/ssh_known_hosts";

/// OpenSSH drop-in config written into the box root.
pub const CONFIG_DROPIN_IN_BOX: &str = "/etc/ssh/ssh_config.d/00-wormhole.conf";

/// Static content of [`CONFIG_DROPIN_IN_BOX`].
pub const CONFIG_DROPIN_CONTENT: &str = concat!(
    "Include /run/wormhole-ssh/config\n",
    "GlobalKnownHostsFile /run/wormhole-ssh/known_hosts\n",
);

pub const DEFAULT_PORT: u16 = 22;

/// Validated destination host and port for `ssh-add -h`, `known_hosts`,
/// `ssh-keyscan`, and generated `ssh_config`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostTarget {
    pub host: String,
    pub port: u16,
}

impl HostTarget {
    pub fn new(host: &str, port: u16) -> Result<Self, String> {
        if port == 0 {
            return Err("SSH port must be between 1 and 65535".to_owned());
        }
        if !is_valid_host(host) {
            return Err(format!("{host:?} is not a valid host name or IP address"));
        }
        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }

    /// Parses `host`, `[host]:port`, or `[ipv6]:port`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix('[') {
            let (host, port_str) = rest
                .split_once("]:")
                .ok_or_else(|| format!("{text:?} must be [host]:port"))?;
            let port: u16 = port_str
                .parse()
                .map_err(|_| format!("{port_str:?} is not a valid port"))?;
            return Self::new(host, port);
        }
        Self::new(text, DEFAULT_PORT)
    }

    /// Format used by OpenSSH `known_hosts`, `ssh-keygen -F`, and `ssh-add -h`.
    #[must_use]
    pub fn known_hosts_pattern(&self) -> String {
        if self.port == DEFAULT_PORT {
            self.host.clone()
        } else {
            format!("[{}]:{}", self.host, self.port)
        }
    }
}

impl fmt::Display for HostTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.port == DEFAULT_PORT {
            write!(f, "{}", self.host)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// Bare DNS name, IPv4, or IPv6. Rejects `user@host`, `a>b` hop chains,
/// wildcards, leading dashes, whitespace, and control characters.
#[must_use]
pub fn is_valid_host(host: &str) -> bool {
    if host.is_empty() || host.starts_with(['-', '.']) {
        return false;
    }
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Kept for manifest validation: accepts bare host, IP, or `[host]:port`.
#[must_use]
pub fn is_plain_host(host: &str) -> bool {
    HostTarget::parse(host).is_ok()
}

/// Safe token for `Host` alias or `User` in `ssh_config` and CLI flags.
#[must_use]
pub fn is_safe_token(token: &str) -> bool {
    !token.is_empty()
        && !token.starts_with('-')
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '@'))
        && !token.contains('@')
}

/// In the foreground, so it dies with the launcher. `-P none`: the box may
/// ask an agent to load a PKCS#11 or FIDO library, and this one runs on the host.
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

/// Concrete host aliases and `Include` patterns extracted from an OpenSSH config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScannedConfig {
    pub aliases: Vec<String>,
    pub includes: Vec<String>,
}

/// Scans `~/.ssh/config` text for concrete `Host` entries (skipping wildcards
/// and negations) and `Include` paths.
#[must_use]
pub fn scan_config_hosts(text: &str) -> ScannedConfig {
    let mut out = ScannedConfig::default();
    let mut seen = BTreeSet::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((keyword, rest)) = split_directive(line) else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("host") {
            for token in split_tokens(rest) {
                if token.contains(['*', '?', '!']) || !is_safe_token(token) {
                    continue;
                }
                if seen.insert(token.to_owned()) {
                    out.aliases.push(token.to_owned());
                }
            }
        } else if keyword.eq_ignore_ascii_case("include") {
            for token in split_tokens(rest) {
                if !token.is_empty() {
                    out.includes.push(token.to_owned());
                }
            }
        }
    }
    out
}

fn strip_comment(line: &str) -> &str {
    line.split_once('#').map_or(line, |(before, _)| before)
}

fn split_directive(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(|c: char| c.is_ascii_whitespace() || c == '=')?;
    let keyword = &line[..idx];
    let rest = line[idx..].trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '=');
    if keyword.is_empty() || rest.is_empty() {
        return None;
    }
    Some((keyword, rest))
}

fn split_tokens(rest: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut chars = rest.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let inner_start = start + 1;
            let mut end = rest.len();
            for (i, ch) in chars.by_ref() {
                if ch == '"' {
                    end = i;
                    break;
                }
            }
            tokens.push(&rest[inner_start..end]);
        } else {
            let mut end = rest.len();
            while let Some(&(i, ch)) = chars.peek() {
                if ch.is_ascii_whitespace() {
                    end = i;
                    break;
                }
                chars.next();
            }
            tokens.push(&rest[start..end]);
        }
    }
    tokens
}

/// Authoritative host configuration resolved by `ssh -G -- <alias>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHost {
    pub alias: String,
    pub target: HostTarget,
    pub user: Option<String>,
    pub identity_files: Vec<String>,
    pub known_hosts_files: Vec<String>,
    /// Set when `ProxyJump` or `ProxyCommand` is configured.
    pub proxy: Option<String>,
}

/// Parses `ssh -G` stdout for `alias`.
pub fn parse_ssh_g(alias: &str, output: &str) -> Result<ResolvedHost, String> {
    if !is_safe_token(alias) {
        return Err(format!("invalid SSH host alias: {alias:?}"));
    }
    let mut hostname: Option<String> = None;
    let mut port: u16 = DEFAULT_PORT;
    let mut user: Option<String> = None;
    let mut identity_files = Vec::new();
    let mut known_hosts_files = Vec::new();
    let mut proxy: Option<String> = None;

    for line in output.lines() {
        let Some((key, val)) = line.split_once(' ') else {
            continue;
        };
        let val = val.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "hostname" => hostname = Some(val.to_owned()),
            "port" => {
                port = val
                    .parse()
                    .map_err(|_| format!("{alias}: invalid port {val:?} from ssh -G"))?;
            }
            "user" => {
                if is_safe_token(val) {
                    user = Some(val.to_owned());
                }
            }
            "identityfile" => identity_files.push(val.to_owned()),
            "userknownhostsfile" | "globalknownhostsfile" => {
                for path in val.split_whitespace() {
                    if path != "none" && !known_hosts_files.iter().any(|p| p == path) {
                        known_hosts_files.push(path.to_owned());
                    }
                }
            }
            "proxyjump" if !val.eq_ignore_ascii_case("none") => {
                proxy = Some(format!("ProxyJump {val}"));
            }
            "proxycommand" if !val.eq_ignore_ascii_case("none") => {
                proxy = Some(format!("ProxyCommand {val}"));
            }
            _ => {}
        }
    }

    let host_str = hostname.as_deref().unwrap_or(alias);
    let target = HostTarget::new(host_str, port)?;
    Ok(ResolvedHost {
        alias: alias.to_owned(),
        target,
        user,
        identity_files,
        known_hosts_files,
        proxy,
    })
}

/// Host-side SSH store at `~/.config/wormhole/ssh.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshStore {
    /// Host aliases granted by default to boxes without an explicit list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<String>,
    /// Custom hosts added via TUI/CLI that are not in `~/.ssh/config`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, CustomHost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomHost {
    pub hostname: String,
    #[serde(default = "default_port", skip_serializing_if = "is_default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn is_default_port(port: &u16) -> bool {
    *port == DEFAULT_PORT
}

pub fn parse_store(text: &str) -> Result<SshStore, String> {
    toml::from_str(text).map_err(|e| format!("ssh.toml is not valid: {}", e.message()))
}

pub fn store_to_toml(store: &SshStore) -> Result<String, String> {
    toml::to_string(store).map_err(|e| format!("cannot serialize ssh.toml: {e}"))
}

/// Parses a user-typed host spec: `[user@]host[:port]` or `[user@][ipv6]:port`.
pub fn parse_custom_spec(input: &str) -> Result<(String, CustomHost), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("host cannot be empty".to_owned());
    }
    let (user, rest) = match trimmed.split_once('@') {
        Some((u, r)) => {
            if !is_safe_token(u) {
                return Err(format!("invalid user {u:?}"));
            }
            (Some(u.to_owned()), r)
        }
        None => (None, trimmed),
    };
    let target = if rest.starts_with('[') {
        HostTarget::parse(rest)?
    } else if let Some((h, p)) = rest.rsplit_once(':')
        && !h.contains(':')
    {
        let port: u16 = p
            .parse()
            .map_err(|_| format!("{p:?} is not a valid port"))?;
        HostTarget::new(h, port)?
    } else {
        HostTarget::new(rest, DEFAULT_PORT)?
    };
    let alias = target.host.clone();
    Ok((
        alias,
        CustomHost {
            hostname: target.host,
            port: target.port,
            user,
            key: None,
        },
    ))
}

/// Effective list of SSH host aliases for a box start.
/// Per-box list overrides defaults; manifest `[access.ssh]` hosts are always included.
#[must_use]
pub fn effective_hosts(
    record_hosts: Option<&[String]>,
    defaults: &[String],
    manifest_hosts: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let base = record_hosts.unwrap_or(defaults);
    for host in base.iter().chain(manifest_hosts.iter()) {
        if seen.insert(host.as_str()) {
            out.push(host.clone());
        }
    }
    out
}

/// A granted host ready to be rendered into `/run/wormhole-ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantedHost {
    pub alias: String,
    pub target: HostTarget,
    pub user: Option<String>,
    /// Path inside the box, e.g. `/run/wormhole-ssh/keys/0.pub`.
    pub pub_key_in_box: Option<String>,
}

/// Renders `/run/wormhole-ssh/config` with strictly allow-listed safe directives.
#[must_use]
pub fn render_box_config(hosts: &[GrantedHost]) -> String {
    if hosts.is_empty() {
        return String::new();
    }
    let mut out = String::from("# Generated by wormhole. Read-only.\n");
    for h in hosts {
        let pattern = if h.alias == h.target.host {
            h.alias.clone()
        } else {
            format!("{} {}", h.alias, h.target.host)
        };
        let _ = writeln!(out, "Host {pattern}");
        let _ = writeln!(out, "    HostName {}", h.target.host);
        if h.target.port != DEFAULT_PORT {
            let _ = writeln!(out, "    Port {}", h.target.port);
        }
        if let Some(user) = &h.user {
            let _ = writeln!(out, "    User {user}");
        }
        if let Some(pub_key) = &h.pub_key_in_box {
            let _ = writeln!(out, "    IdentityFile {pub_key}");
            let _ = writeln!(out, "    IdentitiesOnly yes");
        }
        let _ = writeln!(out, "    IdentityAgent {AGENT_IN_BOX}");
        let _ = writeln!(out, "    ForwardAgent no");
    }
    out
}

/// Confirmation text shown before writing scanned host keys to `known_hosts`.
#[must_use]
pub fn format_trust_prompt(
    target: &HostTarget,
    fingerprints: &str,
    known_hosts_path: &str,
) -> String {
    let mut text = format!(
        "Trust SSH host {target}?\n\n\
         This host is not in {known_hosts_path}.\n\
         Verify the fingerprint(s) before trusting:\n\n"
    );
    for line in fingerprints.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let _ = writeln!(text, "  {trimmed}");
        }
    }
    text.push_str("\nAccept to add these host keys to known_hosts.\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_target_accepts_dns_ipv4_ipv6_and_ports() {
        for (input, want_host, want_port, want_pattern) in [
            ("github.com", "github.com", 22, "github.com"),
            ("185.114.48.232", "185.114.48.232", 22, "185.114.48.232"),
            ("2001:db8::1", "2001:db8::1", 22, "2001:db8::1"),
            (
                "[185.114.48.232]:2222",
                "185.114.48.232",
                2222,
                "[185.114.48.232]:2222",
            ),
            ("[github.com]:22", "github.com", 22, "github.com"),
            (
                "[2001:db8::1]:2222",
                "2001:db8::1",
                2222,
                "[2001:db8::1]:2222",
            ),
        ] {
            let parsed = HostTarget::parse(input).expect(input);
            assert_eq!(parsed.host, want_host);
            assert_eq!(parsed.port, want_port);
            assert_eq!(parsed.known_hosts_pattern(), want_pattern);
        }
    }

    #[test]
    fn host_target_refuses_unsafe_inputs() {
        for bad in [
            "",
            "-oProxyCommand=x",
            ".github.com",
            "git@github.com",
            "jump>github.com",
            "github.com x",
            "*.github.com",
            "[github.com]:0",
            "[github.com]:99999",
            "[github.com]",
            "github.com\nForwardAgent yes",
        ] {
            assert!(HostTarget::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_bare_name_or_host_port_is_plain_host() {
        for host in [
            "github.com",
            "gitlab.example.com",
            "git-1.corp",
            "localhost",
            "185.114.48.232",
            "[185.114.48.232]:2222",
        ] {
            assert!(is_plain_host(host), "{host}");
        }
        for host in [
            "",
            "-oProxyCommand=x",
            ".github.com",
            "git@github.com",
            "jump>github.com",
            "github.com x",
            "*.github.com",
        ] {
            assert!(!is_plain_host(host), "{host}");
        }
    }

    #[test]
    fn scan_config_extracts_concrete_aliases_and_includes() {
        let cfg = "\
            # top comment\n\
            Include config.d/*.conf \"extra conf\"\n\
            Host * !bastion\n\
                ServerAliveInterval 60\n\
            Host prod staging *.corp\n\
                HostName 185.114.48.232\n\
            Host=github.com\n\
                User git\n\
            Host prod\n\
                Port 2222\n";
        let scanned = scan_config_hosts(cfg);
        assert_eq!(scanned.aliases, ["prod", "staging", "github.com"]);
        assert_eq!(scanned.includes, ["config.d/*.conf", "extra conf"]);
    }

    #[test]
    fn parse_ssh_g_reads_fields_and_detects_proxy() {
        let out = "\
            user deploy\n\
            hostname 185.114.48.232\n\
            port 2222\n\
            identityfile ~/.ssh/prod_ed25519\n\
            identityfile ~/.ssh/id_ed25519\n\
            userknownhostsfile /home/n/.ssh/known_hosts /home/n/.ssh/known_hosts2\n\
            globalknownhostsfile /etc/ssh/ssh_known_hosts\n\
            proxyjump none\n";
        let resolved = parse_ssh_g("prod", out).expect("parsed");
        assert_eq!(resolved.alias, "prod");
        assert_eq!(resolved.target.host, "185.114.48.232");
        assert_eq!(resolved.target.port, 2222);
        assert_eq!(resolved.user.as_deref(), Some("deploy"));
        assert_eq!(
            resolved.identity_files,
            ["~/.ssh/prod_ed25519", "~/.ssh/id_ed25519"]
        );
        assert_eq!(
            resolved.known_hosts_files,
            [
                "/home/n/.ssh/known_hosts",
                "/home/n/.ssh/known_hosts2",
                "/etc/ssh/ssh_known_hosts"
            ]
        );
        assert_eq!(resolved.proxy, None);

        let with_jump = "hostname 10.0.0.5\nport 22\nproxyjump bastion\n";
        let jumped = parse_ssh_g("internal", with_jump).expect("parsed");
        assert_eq!(jumped.proxy.as_deref(), Some("ProxyJump bastion"));
    }

    #[test]
    fn render_box_config_emits_only_safe_directives() {
        let granted = vec![GrantedHost {
            alias: "prod".to_owned(),
            target: HostTarget::new("185.114.48.232", 2222).expect("target"),
            user: Some("deploy".to_owned()),
            pub_key_in_box: Some("/run/wormhole-ssh/keys/0.pub".to_owned()),
        }];
        let rendered = render_box_config(&granted);
        assert!(
            rendered.contains("Host prod 185.114.48.232\n"),
            "{rendered}"
        );
        assert!(
            rendered.contains("    HostName 185.114.48.232\n"),
            "{rendered}"
        );
        assert!(rendered.contains("    Port 2222\n"), "{rendered}");
        assert!(rendered.contains("    User deploy\n"), "{rendered}");
        assert!(
            rendered.contains("    IdentityFile /run/wormhole-ssh/keys/0.pub\n"),
            "{rendered}"
        );
        assert!(rendered.contains("    IdentitiesOnly yes\n"), "{rendered}");
        assert!(
            rendered.contains("    IdentityAgent /run/wormhole-ssh/agent.sock\n"),
            "{rendered}"
        );
        assert!(rendered.contains("    ForwardAgent no\n"), "{rendered}");
    }

    #[test]
    fn effective_hosts_respects_per_box_override_and_manifest() {
        let defaults = vec!["github.com".to_owned()];
        let manifest = vec!["gitlab.com".to_owned()];
        assert_eq!(
            effective_hosts(None, &defaults, &manifest),
            ["github.com", "gitlab.com"]
        );
        assert_eq!(
            effective_hosts(Some(&[]), &defaults, &[]),
            Vec::<String>::new()
        );
        let custom = vec!["prod".to_owned(), "gitlab.com".to_owned()];
        assert_eq!(
            effective_hosts(Some(&custom), &defaults, &manifest),
            ["prod", "gitlab.com"]
        );
    }

    #[test]
    fn store_roundtrips_through_toml() {
        let mut store = SshStore {
            defaults: vec!["github.com".to_owned()],
            custom: BTreeMap::new(),
        };
        store.custom.insert(
            "185.114.48.232".to_owned(),
            CustomHost {
                hostname: "185.114.48.232".to_owned(),
                port: 2222,
                user: Some("deploy".to_owned()),
                key: None,
            },
        );
        let toml = store_to_toml(&store).expect("serialize");
        assert_eq!(parse_store(&toml).expect("parse"), store);
    }

    #[test]
    fn parse_custom_spec_handles_user_host_port() {
        let (alias, host) = parse_custom_spec("deploy@185.114.48.232:2222").expect("spec");
        assert_eq!(alias, "185.114.48.232");
        assert_eq!(host.hostname, "185.114.48.232");
        assert_eq!(host.port, 2222);
        assert_eq!(host.user.as_deref(), Some("deploy"));

        let (alias, host) = parse_custom_spec("185.114.48.232").expect("spec");
        assert_eq!(alias, "185.114.48.232");
        assert_eq!(host.port, 22);
        assert_eq!(host.user, None);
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
