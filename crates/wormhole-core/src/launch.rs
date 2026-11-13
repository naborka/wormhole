//! Launch assertions and the banner. The box hands over what it read of
//! itself; every refusal is decided here. Failure is refusal, never a
//! warning: the agent is assumed hostile.

use std::path::{Path, PathBuf};

pub fn refuse_unplanned_rw_mounts(mountinfo: &str, planned: &[&Path]) -> Result<(), String> {
    let unplanned: Vec<String> = rw_mount_points(mountinfo)
        .into_iter()
        .filter(|point| !planned.contains(&point.as_path()))
        .map(|point| {
            format!(
                "host path {} is mounted rw but is not in the plan",
                point.display()
            )
        })
        .collect();
    refuse(unplanned)
}

/// Refuses a box that has not provably given up privilege, from its own
/// `/proc/self/status`: a capability bounding set with nothing beyond
/// `kept`, and no-new-privs, without which a setuid file in the image
/// raises it again.
pub fn refuse_privilege(status: &str, kept: u64) -> Result<(), String> {
    let retained = retained_capabilities(status, kept)
        .ok_or("the box's status names no readable capability bounding set")?;
    let mut violations: Vec<String> = retained
        .into_iter()
        .map(|capability| format!("capability {capability} is still in the bounding set"))
        .collect();
    let no_new_privs = status
        .lines()
        .find_map(|line| line.strip_prefix("NoNewPrivs:"))
        .is_some_and(|value| value.trim() == "1");
    if !no_new_privs {
        violations.push("no-new-privs is not set, so an exec could raise privilege".to_owned());
    }
    refuse(violations)
}

fn refuse(violations: Vec<String>) -> Result<(), String> {
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations.join("; "))
    }
}

/// Reads `/proc/self/mountinfo`, where mount points are escaped: a space arrives as `\040`.
fn rw_mount_points(mountinfo: &str) -> Vec<PathBuf> {
    mountinfo
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let point = fields.nth(4)?;
            let options = fields.next()?;
            options
                .split(',')
                .any(|option| option == "rw")
                .then(|| PathBuf::from(unescape_mount_point(point)))
        })
        .collect()
}

fn unescape_mount_point(point: &str) -> String {
    let mut out = String::with_capacity(point.len());
    let mut chars = point.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let octal: String = chars.clone().take(3).collect();
        match u8::from_str_radix(&octal, 8) {
            Ok(byte) if octal.len() == 3 => {
                out.push(byte as char);
                chars.nth(2);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Indexed by capability bit. A bit past the end is reported by number, never guessed.
const CAPABILITY_NAMES: [&str; 41] = [
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_DAC_READ_SEARCH",
    "CAP_FOWNER",
    "CAP_FSETID",
    "CAP_KILL",
    "CAP_SETGID",
    "CAP_SETUID",
    "CAP_SETPCAP",
    "CAP_LINUX_IMMUTABLE",
    "CAP_NET_BIND_SERVICE",
    "CAP_NET_BROADCAST",
    "CAP_NET_ADMIN",
    "CAP_NET_RAW",
    "CAP_IPC_LOCK",
    "CAP_IPC_OWNER",
    "CAP_SYS_MODULE",
    "CAP_SYS_RAWIO",
    "CAP_SYS_CHROOT",
    "CAP_SYS_PTRACE",
    "CAP_SYS_PACCT",
    "CAP_SYS_ADMIN",
    "CAP_SYS_BOOT",
    "CAP_SYS_NICE",
    "CAP_SYS_RESOURCE",
    "CAP_SYS_TIME",
    "CAP_SYS_TTY_CONFIG",
    "CAP_MKNOD",
    "CAP_LEASE",
    "CAP_AUDIT_WRITE",
    "CAP_AUDIT_CONTROL",
    "CAP_SETFCAP",
    "CAP_MAC_OVERRIDE",
    "CAP_MAC_ADMIN",
    "CAP_SYSLOG",
    "CAP_WAKE_ALARM",
    "CAP_BLOCK_SUSPEND",
    "CAP_AUDIT_READ",
    "CAP_PERFMON",
    "CAP_BPF",
    "CAP_CHECKPOINT_RESTORE",
];

fn retained_capabilities(status: &str, kept: u64) -> Option<Vec<String>> {
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("CapBnd:"))
        .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())?;
    Some(
        (0..64)
            .filter(|bit| mask & !kept & (1u64 << bit) != 0)
            .map(|bit| {
                CAPABILITY_NAMES
                    .get(bit)
                    .map_or_else(|| bit.to_string(), |name| (*name).to_owned())
            })
            .collect(),
    )
}

/// Every host path bound in must be counted: a grant, the CA bundle, a shared login.
pub fn banner(start: &crate::spec::Start) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(dns) = start.dns {
        parts.push(format!("dns: {dns}"));
    }
    if start.root == crate::run::RootMode::Readonly {
        parts.push("root: readonly".to_owned());
    }
    if start.network == crate::manifest::Network::Host {
        parts.push("network: host".to_owned());
    }
    let grants = start.grants.len()
        + start.writable.len()
        + usize::from(start.ca.is_some())
        + start.shared_credentials.len();
    if grants > 0 {
        parts.push(format!("grants: {grants}"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLANNED: &[&str] = &["/", "/proc"];

    fn planned() -> Vec<&'static Path> {
        PLANNED.iter().map(Path::new).collect()
    }

    #[test]
    fn a_box_holding_only_planned_mounts_starts() {
        let mountinfo = concat!(
            "23 1 0:21 / / rw,relatime - tmpfs tmpfs rw\n",
            "24 23 0:22 / /proc rw,nosuid,nodev,noexec - proc proc rw\n",
        );
        assert_eq!(refuse_unplanned_rw_mounts(mountinfo, &planned()), Ok(()));
    }

    #[test]
    fn every_unplanned_rw_mount_is_named_and_a_read_only_one_is_not() {
        let mountinfo = concat!(
            "23 1 0:21 / / rw,relatime - tmpfs tmpfs rw\n",
            "25 23 8:2 /home/me/proj /home/me/proj ro,relatime - ext4 /dev/sda2 rw\n",
            "26 23 8:2 /opt/data /opt/data rw,relatime - ext4 /dev/sda2 rw\n",
            "27 23 8:2 /etc /etc rw - ext4 /dev/sda2 rw\n",
        );
        assert_eq!(
            refuse_unplanned_rw_mounts(mountinfo, &planned()),
            Err(concat!(
                "host path /opt/data is mounted rw but is not in the plan; ",
                "host path /etc is mounted rw but is not in the plan"
            )
            .to_owned())
        );
    }

    #[test]
    fn an_option_that_merely_contains_rw_is_not_read_write() {
        let mountinfo = "23 1 0:21 / /x ro,relatime,errors=continue - ext4 /dev/sda rw\n";
        assert_eq!(refuse_unplanned_rw_mounts(mountinfo, &[]), Ok(()));
    }

    #[test]
    fn an_escaped_mount_point_reads_back_as_the_real_path() {
        let mountinfo = "23 1 0:21 / /home/me/my\\040proj rw,relatime - ext4 /dev/sda rw\n";
        assert_eq!(
            refuse_unplanned_rw_mounts(mountinfo, &[Path::new("/home/me/my proj")]),
            Ok(())
        );
    }

    #[test]
    fn a_short_or_empty_mount_table_is_no_mounts_not_a_panic() {
        assert_eq!(refuse_unplanned_rw_mounts("", &[]), Ok(()));
        assert_eq!(refuse_unplanned_rw_mounts("23 1 0:21 /\n", &[]), Ok(()));
    }

    #[test]
    fn an_empty_bounding_set_starts() {
        let status = "Name:\tsh\nCapBnd:\t0000000000000000\nNoNewPrivs:\t1\nSeccomp:\t0\n";
        assert_eq!(refuse_privilege(status, 0), Ok(()));
    }

    #[test]
    fn a_box_that_could_gain_privilege_by_exec_is_refused() {
        for status in [
            "CapBnd:\t0000000000000000\nNoNewPrivs:\t0\n",
            "CapBnd:\t0000000000000000\n",
        ] {
            assert_eq!(
                refuse_privilege(status, 0),
                Err("no-new-privs is not set, so an exec could raise privilege".to_owned()),
                "{status:?}"
            );
        }
    }

    #[test]
    fn a_retained_capability_is_named() {
        // CAP_SYS_ADMIN is bit 21, CAP_CHOWN is bit 0.
        let status = format!("CapBnd:\t{:016x}\nNoNewPrivs:\t1\n", (1u64 << 21) | 1);
        assert_eq!(
            refuse_privilege(&status, 0),
            Err(concat!(
                "capability CAP_CHOWN is still in the bounding set; ",
                "capability CAP_SYS_ADMIN is still in the bounding set"
            )
            .to_owned())
        );
    }

    #[test]
    fn a_capability_this_build_has_no_name_for_is_reported_by_number() {
        let status = format!("CapBnd:\t{:016x}\nNoNewPrivs:\t1\n", 1u64 << 60);
        assert_eq!(
            refuse_privilege(&status, 0),
            Err("capability 60 is still in the bounding set".to_owned())
        );
    }

    #[test]
    fn the_build_keeps_only_what_unpacking_packages_needs() {
        let kept = crate::spec::RunsAs::Root.kept_capabilities();
        let status = |mask: u64| format!("CapBnd:\t{mask:016x}\nNoNewPrivs:\t1\n");
        let sys_admin = 1u64 << 21;

        assert_eq!(kept & sys_admin, 0);
        assert_eq!(refuse_privilege(&status(kept), kept), Ok(()));
        assert!(refuse_privilege(&status(kept | sys_admin), kept).is_err());
    }

    #[test]
    fn a_status_that_does_not_say_is_refused() {
        assert!(refuse_privilege("Name:\tsh\nNoNewPrivs:\t1\n", 0).is_err());
        assert!(refuse_privilege("CapBnd:\tnot hex\nNoNewPrivs:\t1\n", 0).is_err());
    }

    #[test]
    fn a_baseline_start_has_no_banner() {
        assert_eq!(banner(&run_args()), None);
    }

    #[test]
    fn the_banner_names_only_what_differs_from_the_baseline() {
        let mut args = run_args();
        args.dns = Some("1.1.1.1".parse().expect("address"));
        assert_eq!(banner(&args).as_deref(), Some("dns: 1.1.1.1"));
        args.root = crate::run::RootMode::Readonly;
        args.grants = vec!["/home/n/.ssh".to_owned(), "/home/n/.gnupg".to_owned()];
        assert_eq!(
            banner(&args).as_deref(),
            Some("dns: 1.1.1.1 · root: readonly · grants: 2")
        );
    }

    fn run_args() -> crate::spec::Start {
        crate::spec::Start {
            image: PathBuf::from("/data/boxes/1/root"),
            root: crate::run::RootMode::default(),
            home: PathBuf::from("/data/homes/proj-0123456789ab"),
            workspace: PathBuf::from("/home/n/proj"),
            grants: Vec::new(),
            writable: Vec::new(),
            network: crate::manifest::Network::Own,
            shared_credentials: Vec::new(),
            ca: None,
            dns: None,
            env: std::collections::BTreeMap::new(),
            command: vec!["sh".to_owned()],
            pidfile: PathBuf::from("/data/boxes/1/init.pid"),
        }
    }

    #[test]
    fn the_grant_count_covers_every_host_path_bound_in() {
        let mut args = run_args();
        args.grants = vec!["/home/n/.ssh".to_owned()];
        args.ca = Some("/etc/ssl/certs/ca-certificates.crt".to_owned());
        assert_eq!(banner(&args).as_deref(), Some("grants: 2"));
        args.shared_credentials = vec![(
            "/home/n/.claude/.credentials.json".to_owned(),
            ".claude/.credentials.json".to_owned(),
        )];
        assert_eq!(banner(&args).as_deref(), Some("grants: 3"));
        args.writable = vec!["/home/n/scratch".to_owned()];
        assert_eq!(banner(&args).as_deref(), Some("grants: 4"));
        args.network = crate::manifest::Network::Host;
        assert_eq!(banner(&args).as_deref(), Some("network: host · grants: 4"));
    }
}
