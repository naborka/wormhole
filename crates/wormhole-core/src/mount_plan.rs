//! Default-deny mount planning. Takes already-resolved paths and never
//! touches the filesystem.

use core::fmt;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Component, Path, PathBuf};

use crate::manifest::Network;

pub const BOX_HOSTNAME: &str = "wormhole";

/// The box's own `PATH`, never the host's: a host `PATH` describes a
/// filesystem the box does not have.
pub const BOX_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// The kept home's `.local/bin` first, so a tool installed there outlives the throwaway root.
#[must_use]
pub fn box_path(home: &Path) -> String {
    format!("{}/.local/bin:{BOX_PATH}", home.display())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

/// `resolved` differing from `requested` means the path is a symlink.
/// `target` is where it lands in the box: the same path for a plain grant,
/// elsewhere for a retargeted one like the CA bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub requested: PathBuf,
    pub resolved: PathBuf,
    pub target: PathBuf,
    pub rw: bool,
}

impl Grant {
    pub fn direct(path: impl Into<PathBuf>, rw: bool) -> Self {
        let path = path.into();
        Grant {
            requested: path.clone(),
            resolved: path.clone(),
            target: path,
            rw,
        }
    }

    /// An already-resolved host file bound at another box path: the CA bundle
    /// read-only, a shared login read-write.
    pub fn bound(resolved: impl Into<PathBuf>, target: impl Into<PathBuf>, rw: bool) -> Self {
        let resolved = resolved.into();
        Grant {
            requested: resolved.clone(),
            resolved,
            target: target.into(),
            rw,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MountOp {
    /// An empty tmpfs as the root: what a read-only image is lent into.
    TmpfsRoot,
    Tmpfs {
        target: PathBuf,
        /// Permission bits for the mount point, as passed in `mode=`.
        mode: u32,
    },
    /// A tmpfs that starts as a copy of the image's own directory at `target`:
    /// a bare tmpfs would hide the image's contents.
    TmpfsFrom {
        target: PathBuf,
        image: PathBuf,
        mode: u32,
    },
    /// Synthetic file written into the box, never bound from the host.
    File { target: PathBuf, content: String },
    Bind {
        source: PathBuf,
        target: PathBuf,
        rw: bool,
    },
    /// Relative symlink created inside the box root.
    Symlink { link: PathBuf, to: PathBuf },
    /// One of the fixed nodes from `DEVICES`, bound at the same path.
    Device { path: PathBuf },
    /// A fresh `proc` for this box's PID namespace. Must be mounted by a
    /// process already inside that namespace, or it shows the host's.
    Proc { target: PathBuf },
    /// A `devpts` of the box's own, so tools open pseudo-terminals without seeing the host's.
    DevPts { target: PathBuf },
    /// The image's entries in `dir`, each bound read-only into the writable
    /// layer already there, all but `except`. How a read-only root gets mount
    /// points the image lacks without writing the image. Symlinks are made
    /// again, never followed, and a `dir` reached through one lends nothing.
    Mirror {
        image: PathBuf,
        dir: PathBuf,
        except: Vec<OsString>,
    },
}

impl MountOp {
    /// `None` for `File` and `Symlink`, which write into the root, and for
    /// `Mirror`, whose binds are all read-only. The launch assertion compares the
    /// kernel's rw mount list against these: a new variant that mounts read-write
    /// must answer here.
    pub fn mount_point(&self) -> Option<&Path> {
        match self {
            MountOp::TmpfsRoot => Some(Path::new("/")),
            MountOp::Tmpfs { target, .. }
            | MountOp::TmpfsFrom { target, .. }
            | MountOp::Bind { target, .. }
            | MountOp::Proc { target }
            | MountOp::DevPts { target } => Some(target),
            MountOp::Device { path } => Some(path),
            MountOp::File { .. } | MountOp::Symlink { .. } | MountOp::Mirror { .. } => None,
        }
    }

    /// Where this op makes something inside the box, mount or not.
    fn path(&self) -> Option<&Path> {
        match self {
            MountOp::File { target, .. } => Some(target),
            MountOp::Symlink { link, .. } => Some(link),
            other => other.mount_point(),
        }
    }
}

/// Read-only in the box unless `writable` names it: the host's git runs
/// the hooks and config the agent would write there.
pub const GIT: &str = ".git";

/// The build box's throwaway directory, and the only place an artifact may
/// land. A tmpfs: a file bound anywhere else would leave an empty mount
/// point in the finished image.
pub const BUILD_SCRATCH: &str = "/tmp";

/// `..` is refused before the prefix is believed: `/tmp/../etc/passwd`
/// starts with the scratch and is not in it.
#[must_use]
pub fn is_in_build_scratch(path: &str) -> bool {
    let path = Path::new(path);
    if path.components().any(|part| part == Component::ParentDir) {
        return false;
    }
    path.strip_prefix(BUILD_SCRATCH)
        .is_ok_and(|under| under.file_name().is_some())
}

/// The only host device nodes a box sees: no disk, no input, nothing that
/// identifies the machine. `/dev/tty` is the terminal the box was started
/// from, already held as stdio.
pub const DEVICES: [&str; 6] = [
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
];

/// The build box: the image directory itself as a writable root, plus only
/// what a package manager needs. No workspace, no home, no grants: nothing of
/// yours is reachable while install scripts run. `bound` is
/// `(host source, box target)`, each bound read-only.
pub fn build_ops(image: &Path, resolver: &Resolver, bound: &[(PathBuf, PathBuf)]) -> Vec<MountOp> {
    let mut ops = vec![image_root(image, true)];
    ops.extend(device_ops());
    ops.push(MountOp::Proc {
        target: PathBuf::from("/proc"),
    });
    ops.push(MountOp::Tmpfs {
        target: PathBuf::from(BUILD_SCRATCH),
        mode: 0o1777,
    });
    // Wormhole's own, apart from the scratch a recipe writes into: the host
    // CA bundle lands here, where no artifact can.
    ops.push(MountOp::Tmpfs {
        target: PathBuf::from("/run"),
        mode: 0o755,
    });
    // After both tmpfs, never before: binding a file creates its mount
    // point, and a mount point created before the tmpfs covers it is a
    // file left behind in the finished image.
    ops.extend(bound.iter().map(|(source, target)| MountOp::Bind {
        source: source.clone(),
        target: target.clone(),
        rw: false,
    }));
    ops.push(hosts_op());
    ops.push(resolv_op(resolver));
    ops
}

fn image_root(image: &Path, rw: bool) -> MountOp {
    MountOp::Bind {
        source: image.to_owned(),
        target: PathBuf::from("/"),
        rw,
    }
}

/// `/etc`: synthetic `passwd`, `group`, `hosts` and `resolv.conf` are written
/// there on every start, and the image's own contents must stay visible.
/// `/var`: the package manager keeps its state, locks and caches there.
const WRITABLE_OVER_READONLY: [&str; 2] = ["/etc", "/var"];

/// What every init makes in `/dev`, and a tmpfs starts without. bash's
/// `<(...)` opens `/dev/fd/N`.
const DEVICE_LINKS: [(&str, &str); 4] = [
    ("/dev/fd", "/proc/self/fd"),
    ("/dev/stdin", "/proc/self/fd/0"),
    ("/dev/stdout", "/proc/self/fd/1"),
    ("/dev/stderr", "/proc/self/fd/2"),
];

fn device_ops() -> Vec<MountOp> {
    let mut ops = vec![MountOp::Tmpfs {
        target: PathBuf::from("/dev"),
        mode: 0o755,
    }];
    for device in DEVICES {
        ops.push(MountOp::Device {
            path: PathBuf::from(device),
        });
    }
    for (link, to) in DEVICE_LINKS {
        ops.push(MountOp::Symlink {
            link: PathBuf::from(link),
            to: PathBuf::from(to),
        });
    }
    ops
}

/// A login shell's `/etc/profile` may reset `PATH` before it sources
/// `profile.d`: the box's `PATH` is read back here.
const PROFILE_D_PATH: &str = "/etc/profile.d/00-wormhole.sh";

fn profile_op(home: &Path) -> MountOp {
    MountOp::File {
        target: PathBuf::from(PROFILE_D_PATH),
        content: format!("export PATH=\"{}\"\n", box_path(home)),
    }
}

fn hosts_op() -> MountOp {
    MountOp::File {
        target: PathBuf::from("/etc/hosts"),
        content: format!("127.0.0.1 localhost\n127.0.1.1 {BOX_HOSTNAME}\n"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolver {
    /// One nameserver, the only line of the box's `resolv.conf`.
    Named(IpAddr),
    /// The host's `resolv.conf`, symlinks followed, bound read-only.
    Host(PathBuf),
}

/// Where a box with a network of its own sends names: pasta answers here
/// and asks the host's resolver, a `127.0.0.53` included.
pub const DNS_FORWARD: Ipv4Addr = Ipv4Addr::new(169, 254, 1, 1);

/// The one nameserver the box's `resolv.conf` names. `None`: the host's
/// own file, which only a box on the host's network can use.
pub fn named_resolver(dns: Option<IpAddr>, network: Network) -> Option<IpAddr> {
    match (dns, network) {
        (Some(dns), _) => Some(dns),
        (None, Network::Own) => Some(IpAddr::V4(DNS_FORWARD)),
        (None, Network::Host) => None,
    }
}

fn resolv_op(resolver: &Resolver) -> MountOp {
    let target = PathBuf::from("/etc/resolv.conf");
    match resolver {
        Resolver::Named(dns) => MountOp::File {
            target,
            content: format!("nameserver {dns}\n"),
        },
        Resolver::Host(file) => MountOp::Bind {
            source: file.clone(),
            target,
            rw: false,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    WorkspaceNotAbsolute(PathBuf),
    HomeNotAbsolute(PathBuf),
    GrantNotAbsolute(PathBuf),
    GrantHasDotDot(PathBuf),
    GrantIsSymlink {
        requested: PathBuf,
        resolved: PathBuf,
    },
    GrantOverlapsWorkspace(PathBuf),
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::WorkspaceNotAbsolute(p) => {
                write!(f, "workspace path must be absolute: {}", p.display())
            }
            PlanError::HomeNotAbsolute(p) => {
                write!(f, "home path must be absolute: {}", p.display())
            }
            PlanError::GrantNotAbsolute(p) => {
                write!(f, "grant must be an absolute path: {}", p.display())
            }
            PlanError::GrantHasDotDot(p) => {
                write!(f, "grant must not contain '..': {}", p.display())
            }
            PlanError::GrantIsSymlink {
                requested,
                resolved,
            } => write!(
                f,
                "grant {} is a symlink to {}; grant the real path instead",
                requested.display(),
                resolved.display()
            ),
            PlanError::GrantOverlapsWorkspace(p) => write!(
                f,
                "grant {} holds the workspace, which is already mounted rw",
                p.display()
            ),
        }
    }
}

impl std::error::Error for PlanError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root<'a> {
    /// A throwaway copy of the image, writable. Writes in the box never reach the cached image.
    Image(&'a Path),
    /// The cached image itself, bound read-only, with a tmpfs over the paths
    /// that must be writable. Shared by every box using it: read-only is what
    /// makes that safe.
    ImageReadOnly(&'a Path),
}

/// The passwd entry in `compute` spells the same path.
pub fn home_in_box(user: &User) -> PathBuf {
    PathBuf::from(format!("/home/{}", user.name))
}

pub fn compute(
    workspace: &Path,
    home_src: &Path,
    root: Root<'_>,
    user: &User,
    grants: &[Grant],
    resolver: &Resolver,
) -> Result<Vec<MountOp>, PlanError> {
    if !workspace.is_absolute() {
        return Err(PlanError::WorkspaceNotAbsolute(workspace.to_owned()));
    }
    if !home_src.is_absolute() {
        return Err(PlanError::HomeNotAbsolute(home_src.to_owned()));
    }
    let grants = validate_and_normalize(workspace, grants)?;

    let mut ops = Vec::new();
    match root {
        Root::Image(image) => ops.push(image_root(image, true)),
        Root::ImageReadOnly(image) => {
            ops.push(MountOp::TmpfsRoot);
            // Before everything else that writes into the root: the synthetic `/etc`
            // files below must land in this tmpfs, not in the shared image.
            for target in WRITABLE_OVER_READONLY {
                ops.push(MountOp::TmpfsFrom {
                    target: PathBuf::from(target),
                    image: image.to_owned(),
                    mode: 0o755,
                });
            }
        }
    }
    ops.extend(device_ops());
    ops.push(MountOp::DevPts {
        target: PathBuf::from("/dev/pts"),
    });
    ops.push(MountOp::Symlink {
        link: PathBuf::from("/dev/ptmx"),
        to: PathBuf::from("pts/ptmx"),
    });
    for target in ["/dev/shm", "/tmp", "/run"] {
        ops.push(MountOp::Tmpfs {
            target: PathBuf::from(target),
            mode: 0o1777,
        });
    }
    ops.push(MountOp::Proc {
        target: PathBuf::from("/proc"),
    });
    ops.push(hosts_op());
    ops.push(MountOp::File {
        target: PathBuf::from("/etc/passwd"),
        content: format!(
            "{name}:x:{uid}:{gid}::/home/{name}:/bin/sh\n",
            name = user.name,
            uid = user.uid,
            gid = user.gid
        ),
    });
    ops.push(MountOp::File {
        target: PathBuf::from("/etc/group"),
        content: format!("{name}:x:{gid}:\n", name = user.name, gid = user.gid),
    });
    ops.push(resolv_op(resolver));
    ops.push(profile_op(&home_in_box(user)));
    ops.push(MountOp::Bind {
        source: home_src.to_owned(),
        target: home_in_box(user),
        rw: true,
    });
    ops.push(MountOp::Bind {
        source: workspace.to_owned(),
        target: workspace.to_owned(),
        rw: true,
    });
    for g in &grants {
        ops.push(MountOp::Bind {
            source: g.resolved.clone(),
            target: g.target.clone(),
            rw: g.rw,
        });
    }
    if grants
        .iter()
        .any(|g| g.target == Path::new(crate::ssh::DIR_IN_BOX))
    {
        ops.push(MountOp::File {
            target: PathBuf::from(crate::ssh::CONFIG_DROPIN_IN_BOX),
            content: crate::ssh::CONFIG_DROPIN_CONTENT.to_owned(),
        });
        ops.push(MountOp::Symlink {
            link: PathBuf::from(crate::ssh::KNOWN_HOSTS_IN_BOX),
            to: PathBuf::from(crate::ssh::KNOWN_HOSTS_LINK_TARGET),
        });
    }
    if let Root::ImageReadOnly(image) = root {
        let lent = lend(image, &ops);
        ops.splice(1..1, lent);
    }
    Ok(ops)
}

/// A read-only root's way to every mount point: `/`, and every directory
/// between it and a mount point outside the writable mounts, each a tmpfs
/// lending the image's other entries read-only.
fn lend(image: &Path, ops: &[MountOp]) -> Vec<MountOp> {
    let writable: Vec<&Path> = ops
        .iter()
        .filter_map(|op| match op {
            MountOp::Tmpfs { target, .. }
            | MountOp::TmpfsFrom { target, .. }
            | MountOp::Proc { target }
            | MountOp::DevPts { target }
            | MountOp::Bind {
                target, rw: true, ..
            } => Some(target.as_path()),
            _ => None,
        })
        .collect();
    let paths: Vec<&Path> = ops
        .iter()
        .filter_map(MountOp::path)
        .filter(|path| *path != Path::new("/"))
        .collect();
    let mut dirs = BTreeSet::from([PathBuf::from("/")]);
    for path in &paths {
        if writable.iter().any(|w| path != w && path.starts_with(w)) {
            continue;
        }
        dirs.extend(path.ancestors().skip(1).map(Path::to_path_buf));
    }
    let mut lent = Vec::with_capacity(dirs.len() * 2);
    for dir in dirs {
        let except: BTreeSet<OsString> = paths
            .iter()
            .filter_map(|path| path.strip_prefix(&dir).ok())
            .filter_map(|rest| rest.components().next())
            .map(|first| first.as_os_str().to_owned())
            .collect();
        if dir != Path::new("/") {
            lent.push(MountOp::Tmpfs {
                target: dir.clone(),
                mode: 0o755,
            });
        }
        lent.push(MountOp::Mirror {
            image: image.to_owned(),
            dir,
            except: except.into_iter().collect(),
        });
    }
    lent
}

/// Rejects escapes, collapses duplicates and covered nested grants, and
/// orders the rest so each bind mounts inside the ones above it.
fn validate_and_normalize(workspace: &Path, grants: &[Grant]) -> Result<Vec<Grant>, PlanError> {
    for g in grants {
        if !g.requested.is_absolute() {
            return Err(PlanError::GrantNotAbsolute(g.requested.clone()));
        }
        if g.requested.components().any(|c| c == Component::ParentDir) {
            return Err(PlanError::GrantHasDotDot(g.requested.clone()));
        }
        if !g.target.is_absolute() {
            return Err(PlanError::GrantNotAbsolute(g.target.clone()));
        }
        if g.resolved != g.requested {
            return Err(PlanError::GrantIsSymlink {
                requested: g.requested.clone(),
                resolved: g.resolved.clone(),
            });
        }
        // One inside the workspace is mounted over it: how `.git` is read-only.
        if workspace.starts_with(&g.requested) {
            return Err(PlanError::GrantOverlapsWorkspace(g.requested.clone()));
        }
    }

    let mut sorted: Vec<Grant> = grants.to_vec();
    // By where it lands: a mount inside another must come after it.
    sorted.sort_by(|a, b| (&a.target, &a.requested).cmp(&(&b.target, &b.requested)));
    // The same source at the same target merges to one mount; rw wins
    // because the user explicitly granted it.
    sorted.dedup_by(|dup, kept| {
        if dup.requested == kept.requested && dup.target == kept.target {
            kept.rw |= dup.rw;
            true
        } else {
            false
        }
    });

    let same_path = |g: &Grant| g.target == g.requested;
    let mut kept: Vec<Grant> = Vec::with_capacity(sorted.len());
    for g in sorted {
        // Kept grants mount in order, so the last one at or above a path is what the box sees there.
        let on_top = kept.iter().rev().find(|k| g.target.starts_with(&k.target));
        let covered = same_path(&g) && on_top.is_some_and(|k| same_path(k) && k.rw == g.rw);
        if !covered {
            kept.push(g);
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_path_puts_the_homes_local_bin_first_and_keeps_the_images() {
        let path = box_path(Path::new("/home/me"));
        assert!(path.starts_with("/home/me/.local/bin:"), "{path}");
        assert!(path.ends_with(BOX_PATH), "{path}");
    }

    #[test]
    fn each_synthetic_file_holds_exactly_what_wormhole_writes() {
        let ops = plan(&[]).expect("plan");
        let profile = format!("export PATH=\"/home/nabor/.local/bin:{BOX_PATH}\"\n");
        for (path, content) in [
            ("/etc/hosts", "127.0.0.1 localhost\n127.0.1.1 wormhole\n"),
            ("/etc/passwd", "nabor:x:1000:1000::/home/nabor:/bin/sh\n"),
            ("/etc/group", "nabor:x:1000:\n"),
            (PROFILE_D_PATH, profile.as_str()),
        ] {
            let written: Vec<&str> = ops
                .iter()
                .filter_map(|op| match op {
                    MountOp::File { target, content } if target == Path::new(path) => {
                        Some(content.as_str())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(written, [content], "{path}");
        }
    }

    fn user() -> User {
        User {
            name: "nabor".to_owned(),
            uid: 1000,
            gid: 1000,
        }
    }

    fn host_resolver() -> Resolver {
        Resolver::Host(PathBuf::from("/run/systemd/resolve/stub-resolv.conf"))
    }

    const IMAGE: &str = "/data/images/abc";

    fn plan(grants: &[Grant]) -> Result<Vec<MountOp>, PlanError> {
        plan_with(grants, &host_resolver())
    }

    fn plan_with(grants: &[Grant], resolver: &Resolver) -> Result<Vec<MountOp>, PlanError> {
        compute(
            Path::new("/home/nabor/proj"),
            Path::new("/home/nabor/.local/share/wormhole/workspaces/abc/home"),
            Root::Image(Path::new(IMAGE)),
            &user(),
            grants,
            resolver,
        )
    }

    fn resolv_conf(ops: &[MountOp]) -> Vec<&MountOp> {
        ops.iter()
            .filter(|op| match op {
                MountOp::File { target, .. } | MountOp::Bind { target, .. } => {
                    target == Path::new("/etc/resolv.conf")
                }
                _ => false,
            })
            .collect()
    }

    #[test]
    fn a_trusted_host_ca_is_bound_read_only_at_the_canonical_path() {
        let host_bundle = Path::new("/etc/ca-certificates/extracted/tls-ca-bundle.pem");
        let ops = plan(&[Grant::bound(
            host_bundle,
            crate::ca::CA_BUNDLE_IN_BOX,
            false,
        )])
        .unwrap();
        assert!(
            binds(&ops).contains(&(host_bundle, Path::new(crate::ca::CA_BUNDLE_IN_BOX), false)),
            "{:?}",
            binds(&ops)
        );
    }

    #[test]
    fn a_retargeted_grant_is_never_covered_by_an_ancestor() {
        let ops = plan(&[
            Grant::direct("/etc", true),
            Grant::bound("/etc/ca/bundle.pem", crate::ca::CA_BUNDLE_IN_BOX, false),
        ])
        .unwrap();
        assert!(
            binds(&ops)
                .iter()
                .any(|(_, t, _)| *t == Path::new(crate::ca::CA_BUNDLE_IN_BOX)),
            "{:?}",
            binds(&ops)
        );
    }

    #[test]
    fn a_plan_is_refused_for_each_bad_path() {
        let (workspace, home) = (
            "/home/nabor/proj",
            "/home/nabor/.local/share/wormhole/workspaces/abc/home",
        );
        let path = PathBuf::from;
        let cases: [(&str, &str, &str, Vec<Grant>, PlanError); 8] = [
            (
                "a relative workspace",
                "proj",
                home,
                vec![],
                PlanError::WorkspaceNotAbsolute(path("proj")),
            ),
            (
                "a relative home",
                workspace,
                "home",
                vec![],
                PlanError::HomeNotAbsolute(path("home")),
            ),
            (
                "a relative grant",
                workspace,
                home,
                vec![Grant::direct("opt/data", false)],
                PlanError::GrantNotAbsolute(path("opt/data")),
            ),
            (
                "a grant with ..",
                workspace,
                home,
                vec![Grant::direct("/opt/../etc", false)],
                PlanError::GrantHasDotDot(path("/opt/../etc")),
            ),
            (
                "a relative grant target",
                workspace,
                home,
                vec![Grant {
                    target: path("certs/bundle.pem"),
                    ..Grant::direct("/etc/ca/bundle.pem", false)
                }],
                PlanError::GrantNotAbsolute(path("certs/bundle.pem")),
            ),
            (
                "a symlink grant, naming where it leads",
                workspace,
                home,
                vec![Grant {
                    resolved: path("/etc"),
                    ..Grant::direct("/home/nabor/link", false)
                }],
                PlanError::GrantIsSymlink {
                    requested: path("/home/nabor/link"),
                    resolved: path("/etc"),
                },
            ),
            (
                "a grant of the workspace itself",
                workspace,
                home,
                vec![Grant::direct(workspace, false)],
                PlanError::GrantOverlapsWorkspace(path(workspace)),
            ),
            (
                "a grant holding the workspace",
                workspace,
                home,
                vec![Grant::direct("/home/nabor", false)],
                PlanError::GrantOverlapsWorkspace(path("/home/nabor")),
            ),
        ];
        for (case, workspace, home, grants, refused) in cases {
            let planned = compute(
                Path::new(workspace),
                Path::new(home),
                Root::Image(Path::new(IMAGE)),
                &user(),
                &grants,
                &host_resolver(),
            );
            assert_eq!(planned, Err(refused), "{case}");
        }
    }

    fn binds(ops: &[MountOp]) -> Vec<(&Path, &Path, bool)> {
        ops.iter()
            .filter_map(|op| match op {
                MountOp::Bind { source, target, rw } => {
                    Some((source.as_path(), target.as_path(), *rw))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn workspace_appears_exactly_once_rw_at_host_identical_path() {
        let ops = plan(&[]).unwrap();
        let ws: Vec<_> = binds(&ops)
            .into_iter()
            .filter(|(_, t, _)| *t == Path::new("/home/nabor/proj"))
            .collect();
        assert_eq!(
            ws,
            vec![(
                Path::new("/home/nabor/proj"),
                Path::new("/home/nabor/proj"),
                true
            )]
        );
    }

    fn readonly(workspace: &str, grants: &[Grant]) -> Vec<MountOp> {
        compute(
            Path::new(workspace),
            Path::new("/data/home"),
            Root::ImageReadOnly(Path::new("/data/images/abc")),
            &user(),
            grants,
            &host_resolver(),
        )
        .expect("plan")
    }

    fn position(ops: &[MountOp], found: impl Fn(&MountOp) -> bool) -> usize {
        ops.iter()
            .position(found)
            .unwrap_or_else(|| panic!("not in {ops:#?}"))
    }

    fn lent(ops: &[MountOp]) -> Vec<(&Path, Vec<String>)> {
        ops.iter()
            .filter_map(|op| match op {
                MountOp::Mirror { dir, except, .. } => Some((
                    dir.as_path(),
                    except
                        .iter()
                        .map(|name| name.to_string_lossy().into_owned())
                        .collect(),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_readonly_root_is_a_tmpfs_that_lends_the_image_read_only() {
        let ops = readonly("/w", &[]);

        assert_eq!(ops.first(), Some(&MountOp::TmpfsRoot));
        assert!(
            !ops.iter()
                .any(|op| matches!(op, MountOp::Bind { target, .. } if target == Path::new("/"))),
            "the image bound whole: {ops:#?}"
        );
        let lent = lent(&ops);
        let (root, except) = &lent[0];
        assert_eq!(*root, Path::new("/"));
        for name in ["dev", "etc", "home", "proc", "run", "tmp", "var", "w"] {
            assert!(
                except.iter().any(|n| n == name),
                "{name} lent anyway: {except:?}"
            );
        }
    }

    #[test]
    fn a_readonly_root_gets_a_writable_way_to_every_mount_point() {
        let ops = readonly("/srv/proj", &[Grant::direct("/opt/data", false)]);

        for (dir, child) in [("/home", "nabor"), ("/srv", "proj"), ("/opt", "data")] {
            let tmpfs = position(
                &ops,
                |op| matches!(op, MountOp::Tmpfs { target, .. } if target == Path::new(dir)),
            );
            let lend = position(&ops, |op| {
                matches!(op, MountOp::Mirror { image, dir: lent, except }
                    if image == Path::new("/data/images/abc")
                        && lent == Path::new(dir)
                        && except.iter().any(|n| n == child))
            });
            let bind = position(
                &ops,
                |op| matches!(op, MountOp::Bind { target, .. } if target.parent() == Some(Path::new(dir))),
            );
            assert!(tmpfs < lend && lend < bind, "{dir}: {ops:#?}");
        }
    }

    #[test]
    fn nothing_under_a_writable_mount_is_shadowed() {
        let ops = readonly("/home/nabor/proj", &[Grant::direct("/tmp/x", true)]);

        let lent: Vec<&Path> = lent(&ops).into_iter().map(|(dir, _)| dir).collect();
        assert_eq!(lent, [Path::new("/"), Path::new("/home")]);
    }

    #[test]
    fn a_copied_root_is_writable_already_and_takes_no_read_only_root_step() {
        let ops = compute(
            Path::new("/srv/proj"),
            Path::new("/data/home"),
            Root::Image(Path::new("/data/images/abc")),
            &user(),
            &[],
            &host_resolver(),
        )
        .expect("plan");

        assert!(
            !ops.iter().any(|op| matches!(
                op,
                MountOp::TmpfsRoot | MountOp::TmpfsFrom { .. } | MountOp::Mirror { .. }
            )),
            "{ops:#?}"
        );
    }

    #[test]
    fn lending_is_no_writable_mount_point() {
        let op = MountOp::Mirror {
            image: PathBuf::from("/i"),
            dir: PathBuf::from("/"),
            except: Vec::new(),
        };

        assert_eq!(op.mount_point(), None);
    }

    #[test]
    fn a_readonly_root_gets_writable_etc_and_var_seeded_from_the_image() {
        let image = Path::new("/data/images/abc");
        let ops = compute(
            Path::new("/w"),
            Path::new("/data/home"),
            Root::ImageReadOnly(image),
            &user(),
            &[],
            &host_resolver(),
        )
        .expect("plan");
        for target in ["/etc", "/var"] {
            assert!(
                ops.contains(&MountOp::TmpfsFrom {
                    target: PathBuf::from(target),
                    image: PathBuf::from("/data/images/abc"),
                    mode: 0o755,
                }),
                "{target} missing from {ops:#?}"
            );
        }
    }

    #[test]
    fn the_etc_tmpfs_is_mounted_before_anything_is_written_into_etc() {
        let ops = compute(
            Path::new("/w"),
            Path::new("/data/home"),
            Root::ImageReadOnly(Path::new("/data/images/abc")),
            &user(),
            &[],
            &Resolver::Named("1.1.1.1".parse().expect("address")),
        )
        .expect("plan");
        let tmpfs = ops
            .iter()
            .position(
                |op| matches!(op, MountOp::TmpfsFrom { target, .. } if target == Path::new("/etc")),
            )
            .expect("etc tmpfs");
        for (index, op) in ops.iter().enumerate() {
            if let MountOp::File { target, .. } = op
                && target.starts_with("/etc")
            {
                assert!(
                    tmpfs < index,
                    "{} written before its tmpfs",
                    target.display()
                );
            }
        }
    }

    #[test]
    fn resolv_conf_is_one_op_per_resolver() {
        let target = PathBuf::from("/etc/resolv.conf");
        for (case, resolver, only) in [
            (
                "the host's file, bound read-only",
                host_resolver(),
                MountOp::Bind {
                    source: PathBuf::from("/run/systemd/resolve/stub-resolv.conf"),
                    target: target.clone(),
                    rw: false,
                },
            ),
            (
                "a named resolver as the only line",
                Resolver::Named("1.1.1.1".parse().expect("address")),
                MountOp::File {
                    target: target.clone(),
                    content: "nameserver 1.1.1.1\n".to_owned(),
                },
            ),
        ] {
            let ops = plan_with(&[], &resolver).expect(case);
            assert_eq!(resolv_conf(&ops), [&only], "{case}");
        }
    }

    #[test]
    fn the_build_box_writes_into_the_image_and_reaches_nothing_of_yours() {
        let dns = Resolver::Named("1.1.1.1".parse().expect("address"));
        let ops = build_ops(Path::new("/data/images/abc"), &dns, &[]);
        let sources: Vec<&Path> = ops
            .iter()
            .filter_map(|op| match op {
                MountOp::Bind { source, .. } => Some(source.as_path()),
                _ => None,
            })
            .collect();
        assert_eq!(sources, vec![Path::new("/data/images/abc")]);
        assert!(matches!(
            ops.first(),
            Some(MountOp::Bind { target, rw: true, .. }) if target == Path::new("/")
        ));
    }

    #[test]
    fn the_build_box_gets_the_same_resolver_as_a_running_box() {
        let ops = build_ops(Path::new("/i"), &host_resolver(), &[]);
        assert_eq!(resolv_conf(&ops), resolv_conf(&plan(&[]).unwrap()));
    }

    #[test]
    fn the_root_comes_first_and_parents_mount_before_children() {
        let grants = [
            Grant::direct("/opt/data/sub", true),
            Grant::direct("/opt/data", false),
        ];
        let ops = plan(&grants).unwrap();
        assert_eq!(binds(&ops)[0], (Path::new(IMAGE), Path::new("/"), true));
        let targets: Vec<&Path> = binds(&ops).into_iter().map(|(_, t, _)| t).collect();
        let parent = targets
            .iter()
            .position(|t| *t == Path::new("/opt/data"))
            .unwrap();
        let child = targets
            .iter()
            .position(|t| *t == Path::new("/opt/data/sub"))
            .unwrap();
        assert!(parent < child);
    }

    #[test]
    fn a_retargeted_grant_mounts_after_the_grant_it_lands_inside() {
        let grants = [
            Grant::bound("/etc/ca/bundle.pem", "/opt/ssl/certs/bundle.pem", false),
            Grant::direct("/opt/ssl", true),
        ];
        let ops = plan(&grants).unwrap();
        let targets: Vec<&Path> = binds(&ops).into_iter().map(|(_, t, _)| t).collect();
        let outer = targets
            .iter()
            .position(|t| *t == Path::new("/opt/ssl"))
            .unwrap();
        let inner = targets
            .iter()
            .position(|t| *t == Path::new("/opt/ssl/certs/bundle.pem"))
            .unwrap();
        assert!(outer < inner, "{targets:?}");
    }

    #[test]
    fn ephemeral_tmpfs_covers_dev_shm_tmp_and_run() {
        let ops = plan(&[]).unwrap();
        let tmpfs: Vec<(&Path, u32)> = ops
            .iter()
            .filter_map(|op| match op {
                MountOp::Tmpfs { target, mode } => Some((target.as_path(), *mode)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tmpfs,
            vec![
                (Path::new("/dev"), 0o755),
                (Path::new("/dev/shm"), 0o1777),
                (Path::new("/tmp"), 0o1777),
                (Path::new("/run"), 0o1777),
            ]
        );
    }

    #[test]
    fn only_the_fixed_device_nodes_are_planned() {
        let ops = plan(&[]).unwrap();
        let devices: Vec<&Path> = ops
            .iter()
            .filter_map(|op| match op {
                MountOp::Device { path } => Some(path.as_path()),
                _ => None,
            })
            .collect();
        assert_eq!(
            devices,
            [
                "/dev/null",
                "/dev/zero",
                "/dev/full",
                "/dev/random",
                "/dev/urandom",
                "/dev/tty",
            ]
            .map(Path::new)
        );
    }

    #[test]
    fn dev_is_mounted_before_anything_inside_it() {
        let ops = plan(&[]).unwrap();
        let dev = ops
            .iter()
            .position(
                |op| matches!(op, MountOp::Tmpfs { target, .. } if target == Path::new("/dev")),
            )
            .unwrap();
        for (index, op) in ops.iter().enumerate() {
            let inside = match op {
                MountOp::Device { path } | MountOp::Symlink { link: path, .. } => {
                    Some(path.as_path())
                }
                MountOp::Tmpfs { target, .. } | MountOp::DevPts { target } => {
                    Some(target.as_path())
                }
                _ => None,
            };
            if let Some(path) = inside
                && path != Path::new("/dev")
                && path.starts_with("/dev")
            {
                assert!(dev < index, "{} planned before /dev", path.display());
            }
        }
    }

    /// bash's `<(...)` opens `/dev/fd/N`, and many tools read `/dev/stdin`.
    #[test]
    fn both_boxes_get_the_links_every_init_makes_in_dev() {
        let boxes = [
            ("run", plan(&[]).unwrap()),
            ("build", build_ops(Path::new("/i"), &host_resolver(), &[])),
        ];
        for (name, ops) in boxes {
            for (link, to) in [
                ("/dev/fd", "/proc/self/fd"),
                ("/dev/stdin", "/proc/self/fd/0"),
                ("/dev/stdout", "/proc/self/fd/1"),
                ("/dev/stderr", "/proc/self/fd/2"),
            ] {
                assert!(
                    ops.iter().any(|op| matches!(
                        op,
                        MountOp::Symlink { link: l, to: t }
                            if l == Path::new(link) && t == Path::new(to)
                    )),
                    "{name} box lacks {link}"
                );
            }
        }
    }

    /// Tools that open a pseudo-terminal need the box's own `devpts`, and the
    /// `/dev/ptmx` that glibc's `openpty` starts from.
    #[test]
    fn the_box_gets_its_own_devpts_and_ptmx_link() {
        let ops = plan(&[]).unwrap();
        let pts = ops
            .iter()
            .position(
                |op| matches!(op, MountOp::DevPts { target } if target == Path::new("/dev/pts")),
            )
            .expect("devpts planned");
        let dev = ops
            .iter()
            .position(
                |op| matches!(op, MountOp::Tmpfs { target, .. } if target == Path::new("/dev")),
            )
            .expect("dev planned");
        assert!(dev < pts, "devpts must mount after /dev");
        assert!(
            ops.iter().any(|op| matches!(
                op,
                MountOp::Symlink { link, to }
                    if link == Path::new("/dev/ptmx") && to == Path::new("pts/ptmx")
            )),
            "ptmx link missing"
        );
    }

    /// Read-only: a build that wrote back through one would change a file the
    /// digest already named.
    #[test]
    fn an_artifact_is_bound_read_only_onto_the_scratch_after_it_exists() {
        let artifact = (
            PathBuf::from("/data/artifacts/abc"),
            PathBuf::from("/tmp/rustup-init"),
        );
        let ops = build_ops(Path::new("/i"), &host_resolver(), &[artifact]);
        let scratch = ops
            .iter()
            .position(|op| matches!(op, MountOp::Tmpfs { target, .. } if target == Path::new(BUILD_SCRATCH)))
            .expect("scratch tmpfs");
        let bound = ops
            .iter()
            .position(|op| matches!(op, MountOp::Bind { target, .. } if target == Path::new("/tmp/rustup-init")))
            .expect("artifact bound");
        assert!(scratch < bound, "{ops:#?}");
        assert!(
            binds(&ops).contains(&(
                Path::new("/data/artifacts/abc"),
                Path::new("/tmp/rustup-init"),
                false
            )),
            "{ops:#?}"
        );
    }

    #[test]
    fn proc_is_planned_once_at_slash_proc() {
        let ops = plan(&[]).unwrap();
        let proc: Vec<&Path> = ops
            .iter()
            .filter_map(|op| match op {
                MountOp::Proc { target } => Some(target.as_path()),
                _ => None,
            })
            .collect();
        assert_eq!(proc, vec![Path::new("/proc")]);
    }

    #[test]
    fn a_box_with_its_own_network_asks_pasta_for_names_unless_it_names_a_resolver() {
        let dns: IpAddr = "1.1.1.1".parse().expect("an address");
        assert_eq!(named_resolver(Some(dns), Network::Own), Some(dns));
        assert_eq!(
            named_resolver(None, Network::Own),
            Some(IpAddr::V4(DNS_FORWARD))
        );
        assert_eq!(named_resolver(Some(dns), Network::Host), Some(dns));
        assert_eq!(named_resolver(None, Network::Host), None);
    }

    #[test]
    fn a_grant_inside_the_workspace_is_mounted_over_it() {
        let ops = plan(&[Grant::direct("/home/nabor/proj/.git", false)]).expect("planned");
        let at = |target: &str| {
            ops.iter()
                .position(|op| op.mount_point() == Some(Path::new(target)))
        };
        let git = at("/home/nabor/proj/.git").expect("the .git bind");
        assert!(at("/home/nabor/proj") < Some(git));
        assert!(matches!(ops[git], MountOp::Bind { rw: false, .. }));
    }

    #[test]
    fn duplicate_grants_with_conflicting_modes_normalize_to_one_rw_mount() {
        let grants = [
            Grant::direct("/opt/data", false),
            Grant::direct("/opt/data", true),
        ];
        for order in [[0, 1], [1, 0]] {
            let ops = plan(&[grants[order[0]].clone(), grants[order[1]].clone()]).unwrap();
            let data_binds: Vec<_> = binds(&ops)
                .into_iter()
                .filter(|(_, t, _)| *t == Path::new("/opt/data"))
                .collect();
            assert_eq!(
                data_binds,
                vec![(Path::new("/opt/data"), Path::new("/opt/data"), true)],
                "order {order:?}"
            );
        }
    }

    #[test]
    fn a_nested_grant_is_kept_only_when_its_parent_cannot_serve_it() {
        let (ro, rw) = (false, true);
        let sub = "/opt/data/sub";
        let cases: [(&str, Vec<Grant>, &str, &[bool]); 7] = [
            (
                "read-only inside read-only is served by its parent",
                vec![Grant::direct("/opt/data", ro), Grant::direct(sub, ro)],
                sub,
                &[],
            ),
            (
                "writable inside writable is served by its parent",
                vec![Grant::direct("/opt/data", rw), Grant::direct(sub, rw)],
                sub,
                &[],
            ),
            (
                "writable inside read-only keeps its own bind",
                vec![Grant::direct("/opt/data", ro), Grant::direct(sub, rw)],
                sub,
                &[rw],
            ),
            (
                "read-only inside writable keeps its own bind",
                vec![Grant::direct("/opt/data", rw), Grant::direct(sub, ro)],
                sub,
                &[ro],
            ),
            (
                "read-only inside writable inside read-only keeps its own bind",
                vec![
                    Grant::direct("/opt", ro),
                    Grant::direct("/opt/data", rw),
                    Grant::direct(sub, ro),
                ],
                sub,
                &[ro],
            ),
            (
                "writable inside read-only inside writable keeps its own bind",
                vec![
                    Grant::direct("/opt", rw),
                    Grant::direct("/opt/data", ro),
                    Grant::direct(sub, rw),
                ],
                sub,
                &[rw],
            ),
            (
                "a grant inside a retargeted one keeps its own bind",
                vec![
                    Grant::direct("/opt", rw),
                    Grant::bound("/etc/ca/certs", "/opt/ssl", ro),
                    Grant::direct("/opt/ssl/certs", rw),
                ],
                "/opt/ssl/certs",
                &[rw],
            ),
        ];
        for (case, grants, child, modes) in cases {
            let ops = plan(&grants).expect(case);
            let child = Path::new(child);
            let at_child: Vec<(&Path, bool)> = binds(&ops)
                .into_iter()
                .filter(|(_, target, _)| *target == child)
                .map(|(source, _, rw)| (source, rw))
                .collect();
            let expected: Vec<(&Path, bool)> = modes.iter().map(|rw| (child, *rw)).collect();
            assert_eq!(at_child, expected, "{case}");
            let targets: Vec<&Path> = binds(&ops).into_iter().map(|(_, t, _)| t).collect();
            if let Some(at) = targets.iter().position(|target| *target == child) {
                assert!(
                    !targets[at + 1..]
                        .iter()
                        .any(|later| child.starts_with(later)),
                    "{case}: mounted over after its own bind: {targets:?}"
                );
            }
        }
    }

    #[test]
    fn grants_default_ro_and_rw_is_explicit() {
        let ops = plan(&[
            Grant::direct("/opt/ro", false),
            Grant::direct("/opt/rw", true),
        ])
        .unwrap();
        let b = binds(&ops);
        assert!(b.contains(&(Path::new("/opt/ro"), Path::new("/opt/ro"), false)));
        assert!(b.contains(&(Path::new("/opt/rw"), Path::new("/opt/rw"), true)));
    }

    mod properties {
        use super::*;
        use proptest::prelude::*;

        // Plain grants only: one symlink refuses the whole plan, leaving nothing to check.
        fn arb_grant() -> impl Strategy<Value = Grant> {
            (proptest::collection::vec("[a-z]{1,8}", 1..4), any::<bool>())
                .prop_map(|(segs, rw)| Grant::direct(format!("/{}", segs.join("/")), rw))
        }

        proptest! {
            #[test]
            fn no_planned_source_lies_outside_workspace_home_and_grants(
                grants in proptest::collection::vec(arb_grant(), 0..8)
            ) {
                let workspace = Path::new("/home/nabor/proj");
                let home = Path::new("/data/home");
                let image = Path::new("/box-image");
                let resolver = host_resolver();
                let Ok(ops) = compute(workspace, home, Root::Image(image), &user(), &grants, &resolver) else {
                    return Ok(()); // rejection is always a safe outcome
                };
                for op in &ops {
                    if let MountOp::Bind { source, .. } = op {
                        let allowed = source == workspace
                            || source == home
                            || source == image
                            || resolver == Resolver::Host(source.clone())
                            || grants.iter().any(|g| g.resolved == *source);
                        prop_assert!(allowed, "unplanned source {source:?}");
                    }
                }
            }
        }
    }
}
