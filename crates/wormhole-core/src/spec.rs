//! What a box is started with. [`Start`] is what a launch asks for, in
//! the host's terms. [`BoxSpec`] is what the box's PID 1 is told, with
//! every decision already made: it only performs.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mount_plan::{BOX_HOSTNAME, MountOp, box_path};
use crate::run::RootMode;

/// Everything of the host a box is handed. The banner is read off this,
/// so no host path is bound in without being counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The box's root: a throwaway copy of the image, or the image itself when read-only.
    pub image: PathBuf,
    pub root: RootMode,
    pub home: PathBuf,
    pub workspace: PathBuf,
    /// Host paths bound read-only, as the manifest names them.
    pub grants: Vec<String>,
    /// Host paths bound read-write.
    pub writable: Vec<String>,
    /// `(host file, path relative to the box home)`, bound read-write.
    pub shared_credentials: Vec<(String, String)>,
    /// A host CA bundle bound over the box's own.
    pub ca: Option<String>,
    /// `None` is the host's own `/etc/resolv.conf`, bound read-only.
    pub dns: Option<IpAddr>,
    /// The declared environment, before the box's own names are added.
    pub env: BTreeMap<String, String>,
    pub command: Vec<String>,
    /// Where the host pid of the box's PID 1 is written, for `attach`.
    pub pidfile: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunsAs {
    /// Your own uid, with no capability and behind the seccomp filter.
    You,
    /// Uid 0 in the box, with what unpacking packages needs. The build only.
    Root,
}

impl RunsAs {
    /// The capability bounding set the box keeps, as a mask. The build
    /// keeps Docker's default set, less the network and audit ones, which
    /// mean nothing on the host's network: never CAP_SYS_ADMIN.
    #[must_use]
    pub fn kept_capabilities(self) -> u64 {
        match self {
            RunsAs::You => 0,
            // CHOWN, DAC_OVERRIDE, FOWNER, FSETID, KILL, SETGID, SETUID,
            // SETPCAP, SYS_CHROOT, MKNOD, SETFCAP.
            RunsAs::Root => [0, 1, 3, 4, 5, 6, 7, 8, 18, 27, 31]
                .iter()
                .fold(0, |mask, bit| mask | 1 << bit),
        }
    }

    /// The one line of the box's uid or gid map. Outside is always you.
    #[must_use]
    pub fn id_map(self, id: u32) -> String {
        match self {
            RunsAs::You => format!("{id} {id} 1"),
            RunsAs::Root => format!("0 {id} 1"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxSpec {
    pub ops: Vec<MountOp>,
    pub runs_as: RunsAs,
    /// The command's whole environment.
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub command: Vec<String>,
    pub pidfile: Option<PathBuf>,
}

/// Names wormhole sets itself; declaring one is refused.
pub const BOX_OWN_ENV: [&str; 3] = ["HOME", "HOSTNAME", "PATH"];

#[must_use]
pub fn box_own_refusal(name: &str) -> String {
    format!("{name} is the box's own: wormhole sets it, so it cannot be declared")
}

#[must_use]
pub fn box_env(mut declared: BTreeMap<String, String>, home: &Path) -> BTreeMap<String, String> {
    declared.insert("HOME".to_owned(), home.display().to_string());
    declared.insert("HOSTNAME".to_owned(), BOX_HOSTNAME.to_owned());
    declared.insert("PATH".to_owned(), box_path(home));
    declared
}

pub fn to_json(spec: &BoxSpec) -> Result<String, String> {
    serde_json::to_string(spec).map_err(|e| format!("cannot write the box spec: {e}"))
}

pub fn from_json(text: &str) -> Result<BoxSpec, String> {
    serde_json::from_str(text).map_err(|e| format!("cannot read the box spec: {e}"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_spec_survives_the_trip_to_the_box() {
        let spec = BoxSpec {
            ops: vec![
                MountOp::TmpfsRoot,
                MountOp::Mirror {
                    image: PathBuf::from("/data/images/abc"),
                    dir: PathBuf::from("/"),
                    except: vec![OsString::from("etc"), OsString::from("with space")],
                },
                MountOp::File {
                    target: PathBuf::from("/etc/hosts"),
                    content: "127.0.0.1 localhost\n".to_owned(),
                },
                MountOp::Bind {
                    source: PathBuf::from("/home/me/proj"),
                    target: PathBuf::from("/home/me/proj"),
                    rw: true,
                },
            ],
            runs_as: RunsAs::You,
            env: env(&[("TERM", "xterm"), ("QUOTED", "a \"b\" c\n")]),
            cwd: PathBuf::from("/home/me/proj"),
            command: vec!["sh".to_owned(), "-c".to_owned(), "echo \"hi\"".to_owned()],
            pidfile: Some(PathBuf::from("/data/boxes/1/init.pid")),
        };

        let back = from_json(&to_json(&spec).expect("written")).expect("read");

        assert_eq!(back, spec);
    }

    #[test]
    fn the_box_names_itself_whatever_was_declared() {
        let declared = env(&[("PATH", "/host/bin"), ("HOME", "/root"), ("TERM", "xterm")]);

        let told = box_env(declared, Path::new("/home/me"));

        assert_eq!(told["HOME"], "/home/me");
        assert_eq!(told["HOSTNAME"], BOX_HOSTNAME);
        assert_eq!(told["PATH"], box_path(Path::new("/home/me")));
        assert_eq!(told["TERM"], "xterm");
    }

    #[test]
    fn you_keep_your_id_and_the_build_is_root_inside_only() {
        assert_eq!(RunsAs::You.id_map(1000), "1000 1000 1");
        assert_eq!(RunsAs::Root.id_map(1000), "0 1000 1");
    }
}
