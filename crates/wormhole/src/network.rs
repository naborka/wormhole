//! A box's own network: pasta gives it the internet, and routes take
//! this machine's addresses away from it.

use std::net::IpAddr;
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::Command;

use nix::errno::Errno;
use nix::sys::socket::{AddressFamily, MsgFlags, SockFlag, SockProtocol, SockType};
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{ForkResult, Pid, fork};
use wormhole_core::{mount_plan, spec};

/// Looked up on the launcher's `PATH`, where the helper finds it too.
const PASTA: &str = "pasta";

pub(crate) fn pasta_installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(PASTA).is_file()))
}

/// No port reaches in, none of the box's reaches this machine's loopback,
/// and names asked at `DNS_FORWARD` go to this machine's resolver.
fn pasta_args(boxed: Pid) -> Vec<String> {
    let mut args: Vec<String> = ["--config-net", "--no-map-gw", "--quiet"]
        .into_iter()
        .chain(["-t", "none", "-u", "none", "-T", "none", "-U", "none"])
        .map(str::to_owned)
        .collect();
    args.extend([
        "--dns-forward".to_owned(),
        mount_plan::DNS_FORWARD.to_string(),
    ]);
    args.push(boxed.to_string());
    args
}

/// The helper that runs pasta, made before the unshare: it has to stay
/// on this machine's network.
pub(crate) struct Helper {
    go: OwnedFd,
    pid: Pid,
    refused: Vec<IpAddr>,
}

impl Helper {
    pub(crate) fn start() -> Result<Self, String> {
        let refused = spec::refused_destinations(&host_addresses()?);
        let (wait, go) = nix::unistd::pipe2(nix::fcntl::OFlag::O_CLOEXEC)
            .map_err(|e| format!("cannot make a pipe: {e}"))?;
        // SAFETY: `wormhole` is single-threaded, so the child inherits no
        // lock another thread held.
        #[expect(unsafe_code, reason = "the helper must keep this process's namespaces")]
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                drop(go);
                // Nothing to read: the box ended before it had a network.
                if nix::unistd::read(&wait, &mut [0]) != Ok(1) {
                    std::process::exit(1);
                }
                let configured = Command::new(PASTA)
                    .args(pasta_args(nix::unistd::getppid()))
                    .status();
                std::process::exit(i32::from(!configured.is_ok_and(|status| status.success())))
            }
            Ok(ForkResult::Parent { child }) => Ok(Helper {
                go,
                pid: child,
                refused,
            }),
            Err(e) => Err(format!("cannot start pasta's helper: {e}")),
        }
    }

    /// After the unshare: pasta joins the new network and returns once it
    /// is set up. Then this process, which still holds the capability,
    /// takes this machine's addresses away from it.
    pub(crate) fn connect(self) -> Result<(), String> {
        nix::unistd::write(&self.go, &[1])
            .map_err(|e| format!("cannot wake pasta's helper: {e}"))?;
        match waitpid(self.pid, None) {
            Ok(WaitStatus::Exited(_, 0)) => refuse(&self.refused),
            _ => Err("pasta could not give the box its network".to_owned()),
        }
    }
}

/// One unread would stay in the box's reach, so a failure stops the start.
fn host_addresses() -> Result<Vec<IpAddr>, String> {
    let interfaces = nix::ifaddrs::getifaddrs()
        .map_err(|e| format!("cannot read this machine's addresses: {e}"))?;
    Ok(interfaces
        .filter_map(|interface| {
            let address = interface.address?;
            address
                .as_sockaddr_in()
                .map(|v4| IpAddr::V4(v4.ip()))
                .or_else(|| address.as_sockaddr_in6().map(|v6| IpAddr::V6(v6.ip())))
        })
        .collect())
}

/// A `prohibit` route to each, over netlink from this process: an `ip`
/// it ran would lose the capability at exec.
fn refuse(addresses: &[IpAddr]) -> Result<(), String> {
    let routes = nix::sys::socket::socket(
        AddressFamily::Netlink,
        SockType::Raw,
        SockFlag::SOCK_CLOEXEC,
        SockProtocol::NetlinkRoute,
    )
    .map_err(|e| format!("cannot open the box's routes: {e}"))?;
    for (seq, address) in (1..).zip(addresses) {
        let said = |e: Errno| format!("cannot refuse {address} to the box: {e}");
        nix::sys::socket::send(
            routes.as_raw_fd(),
            &prohibit(*address, seq),
            MsgFlags::empty(),
        )
        .map_err(said)?;
        let mut ack = [0; 64];
        nix::sys::socket::recv(routes.as_raw_fd(), &mut ack, MsgFlags::empty()).map_err(said)?;
        // An `nlmsgerr`: the 16-byte header, then minus the errno, 0 for done.
        let error = i32::from_ne_bytes([ack[16], ack[17], ack[18], ack[19]]);
        if error != 0 && error != -nix::libc::EEXIST {
            return Err(said(Errno::from_raw(-error)));
        }
    }
    Ok(())
}

/// `NLM_F_REQUEST | NLM_F_ACK | NLM_F_EXCL | NLM_F_CREATE`.
const NEW_ROUTE: u16 = 0x0605;

/// One `RTM_NEWROUTE`: the header, the route, and its one destination.
fn prohibit(address: IpAddr, seq: u32) -> Vec<u8> {
    use nix::libc;
    // AF_INET and AF_INET6, as the one byte `rtmsg` holds them.
    let (family, prefix, octets): (u8, u8, Vec<u8>) = match address {
        IpAddr::V4(v4) => (2, 32, v4.octets().into()),
        IpAddr::V6(v6) => (10, 128, v6.octets().into()),
    };
    let attribute = 4 + u16::from(prefix / 8);
    let mut message = Vec::with_capacity(48);
    message.extend((28 + u32::from(attribute)).to_ne_bytes());
    message.extend(libc::RTM_NEWROUTE.to_ne_bytes());
    message.extend(NEW_ROUTE.to_ne_bytes());
    message.extend(seq.to_ne_bytes());
    message.extend(0u32.to_ne_bytes());
    message.extend([
        family,
        prefix,
        0,
        0,
        libc::RT_TABLE_MAIN,
        libc::RTPROT_STATIC,
        libc::RT_SCOPE_UNIVERSE,
        libc::RTN_PROHIBIT,
    ]);
    message.extend(0u32.to_ne_bytes());
    message.extend(attribute.to_ne_bytes());
    message.extend(libc::RTA_DST.to_ne_bytes());
    message.extend(octets);
    message
}
