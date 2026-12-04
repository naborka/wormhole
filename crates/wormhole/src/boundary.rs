//! The boundary: runs a command in fresh user, mount, UTS, IPC and PID
//! namespaces, pivoted into a root built from the mount plan. Decisions
//! live in `wormhole_core`; this module only performs them.
//!
//! Three processes: the launcher spawns `__boxed`, which unshares the
//! user, UTS, IPC and PID namespaces and forks. That fork is the box's PID 1:
//! it unshares the mount namespace, builds the root, pivots into it,
//! narrows, and runs the command as its child, reaping every orphan.
//! `__boxed` only waits and reports how the box ended.
//!
//! Why the fork: `unshare` grants capabilities to the calling process
//! only, and an `execve` by a non-root user drops them, so every mount
//! must happen in a process that has not exec'd since the unshare. And
//! `proc` shows the PID namespace of whoever mounts it, while
//! `unshare(CLONE_NEWPID)` puts only the caller's children in the new
//! one. PID 1 doing all of it satisfies both.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::ffi::{CString, OsString};
use std::fs;
use std::net::IpAddr;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use nix::errno::Errno;
use nix::mount::{MntFlags, MsFlags, mount, umount2};
use nix::sched::{CloneFlags, unshare};
use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::{ForkResult, Pid, execve, fork};
use wormhole_core::ca;
use wormhole_core::launch;
use wormhole_core::limits;
use wormhole_core::manifest::Network;
use wormhole_core::mount_plan::{self, BOX_HOSTNAME, MountOp, Root, User, home_in_box};
use wormhole_core::registry;
use wormhole_core::run::{RootMode, WaitOutcome, exit_code};
use wormhole_core::spec::{self, BoxSpec, RunsAs, Start};
use wormhole_core::ssh;

use crate::confined::{Confined, procfd};
use crate::network;

const SPEC: &str = "spec.json";
const ROOT: &str = "root";

/// Resolves every host path before a root is copied or a process
/// spawned, so a refusal costs nothing.
pub fn plan(start: &Start) -> Result<BoxSpec, String> {
    let user = current_user()?;
    let home = home_in_box(&user);
    let read_only = [&start.grants[..], &[mount_plan::GIT.to_owned()]].concat();
    let mut grants = resolve_grants(&start.workspace, &read_only, false)?;
    grants.extend(resolve_grants(&start.workspace, &start.writable, true)?);
    if let Some(ca) = &start.ca {
        let real =
            fs::canonicalize(ca).map_err(|e| format!("cannot resolve the CA bundle {ca}: {e}"))?;
        grants.push(mount_plan::Grant::bound(real, ca::CA_BUNDLE_IN_BOX, false));
    }
    if let Some(agent) = &start.ssh {
        let real = fs::canonicalize(&agent.dir)
            .map_err(|e| format!("cannot resolve {}: {e}", agent.dir.display()))?;
        grants.push(mount_plan::Grant::bound(real, ssh::DIR_IN_BOX, false));
    }
    for (source, relative) in &start.shared_credentials {
        let real = fs::canonicalize(source)
            .map_err(|e| format!("cannot resolve the credential file {source}: {e}"))?;
        grants.push(mount_plan::Grant::bound(real, home.join(relative), true));
    }
    let root = match start.root {
        RootMode::Copy => Root::Image(&start.image),
        RootMode::Readonly => Root::ImageReadOnly(&start.image),
    };
    let ops = mount_plan::compute(
        &start.workspace,
        &start.home,
        root,
        &user,
        &grants,
        &resolver(start.dns, start.network)?,
    )
    .map_err(|e| format!("mount plan refused: {e}"))?;
    Ok(BoxSpec {
        ops,
        runs_as: RunsAs::You,
        network: start.network,
        env: spec::box_env(start.env.clone(), &home),
        cwd: start.workspace.clone(),
        command: start.command.clone(),
        pidfile: Some(start.pidfile.clone()),
    })
}

/// Returns the box's exit code. While the box runs, listens on `ctl_path`
/// (owner-only, host-side, never mounted in the box) for live SSH agent
/// start/stop requests from the panel or CLI.
pub(crate) fn run(
    spec: &BoxSpec,
    limits: &limits::Limits,
    ctl_path: &Path,
    ssh_agent: &mut crate::ssh_agent::Agent,
) -> Result<i32, String> {
    use std::io::{BufRead as _, Write as _};
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;

    let properties = limits.properties().map_err(|e| e.to_string())?;
    let (mut child, _dir) = boxed(spec, &properties)?;
    let _ = fs::remove_file(ctl_path);
    let listener = UnixListener::bind(ctl_path)
        .map_err(|e| format!("cannot bind {}: {e}", ctl_path.display()))?;
    let _ = fs::set_permissions(ctl_path, fs::Permissions::from_mode(0o600));
    let _ = listener.set_nonblocking(true);

    let mut child = child.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound if !properties.is_empty() => format!(
            "[limits] needs `{SCOPE_MAKER}`, and this host has none: a box is \
             limited by the scope the user's systemd runs it in"
        ),
        _ => format!("cannot spawn the box: {e}"),
    })?;
    let _quiet = ignore_terminal_signals();
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("cannot wait for the box: {e}"))?
        {
            let _ = fs::remove_file(ctl_path);
            return Ok(exit_code(wait_outcome(status)));
        }
        let mut pfd = [nix::poll::PollFd::new(
            listener.as_fd(),
            nix::poll::PollFlags::POLLIN,
        )];
        let _ = nix::poll::poll(&mut pfd, nix::poll::PollTimeout::from(100u16));
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut line = String::new();
            let _ = std::io::BufReader::new(&stream).read_line(&mut line);
            let reply = match line.trim() {
                "ssh-ensure" => match ssh_agent.ensure_running() {
                    Ok(()) => "ok\n".to_owned(),
                    Err(e) => format!("err: {e}\n"),
                },
                "ssh-stop" => {
                    ssh_agent.stop();
                    "ok\n".to_owned()
                }
                other => format!("err: unknown command {other}\n"),
            };
            let _ = stream.write_all(reply.as_bytes());
        }
    }
}

/// Runs the build script as root in a box whose root is the image being
/// built. `artifacts` is `(host file, path in the box)`, bound read-only;
/// `ca` is the host's CA bundle.
pub fn build(
    image: &Path,
    script: &str,
    dns: Option<IpAddr>,
    network: Network,
    artifacts: &[(String, String)],
    ca: Option<String>,
) -> Result<(), String> {
    let mut bound: Vec<(PathBuf, PathBuf)> = artifacts
        .iter()
        .map(|(source, target)| (PathBuf::from(source), PathBuf::from(target)))
        .collect();
    let mut env = BTreeMap::new();
    if let Some(ca) = &ca {
        // Never over the image's own bundle: the `ca-certificates`
        // package writes that one while the build runs.
        bound.push((PathBuf::from(ca), PathBuf::from(ca::CA_BUNDLE_IN_BUILD)));
        env.extend(
            ca::readers_pointing_at(ca::CA_BUNDLE_IN_BUILD)
                .map(|(name, bundle)| (name.to_owned(), bundle)),
        );
    }
    let spec = BoxSpec {
        ops: mount_plan::build_ops(image, &resolver(dns, network)?, &bound),
        runs_as: RunsAs::Root,
        network,
        env: spec::box_env(env, Path::new("/root")),
        cwd: PathBuf::from("/"),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        pidfile: None,
    };
    // Terminal signals are not ignored: Ctrl-C ends this process, and
    // the build box with it.
    let (mut child, _dir) = boxed(&spec, &[])?;
    let status = child
        .status()
        .map_err(|e| format!("cannot start the build box: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "the manifest's setup failed inside the box (exit {})",
            status.code().unwrap_or(-1)
        ))
    }
}

const SCOPE_MAKER: &str = "systemd-run";

/// With `limits`, `systemd-run --scope` enters the scope before it
/// becomes `__boxed`, so the box is never outside its limits.
fn boxed(spec: &BoxSpec, limits: &[String]) -> Result<(Command, tempfile::TempDir), String> {
    if spec.network == Network::Own && !network::pasta_installed() {
        return Err(wormhole_core::doctor::outcome::NO_PASTA.to_owned());
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    let dir = tempfile::tempdir().map_err(|e| format!("cannot create the box's directory: {e}"))?;
    let text = spec::to_json(spec)?;
    fs::create_dir(dir.path().join(ROOT))
        .and_then(|()| fs::write(dir.path().join(SPEC), text))
        .map_err(|e| format!("cannot write the box spec: {e}"))?;
    let mut child = if limits.is_empty() {
        Command::new(exe)
    } else {
        let mut scoped = Command::new(SCOPE_MAKER);
        scoped.args(["--user", "--scope", "--quiet", "--collect"]);
        for property in limits {
            scoped.arg("--property").arg(property);
        }
        scoped.arg("--").arg(exe);
        scoped
    };
    child.arg("__boxed").arg(dir.path());
    die_with_launcher(&mut child);
    Ok((child, dir))
}

/// `env` is what the session declares; the box's own names are added here.
pub(crate) fn attach(
    init: &crate::attach::Init,
    workspace: &Path,
    command: &[String],
    env: BTreeMap<String, String>,
) -> ! {
    let user = match current_user() {
        Ok(user) => user,
        Err(e) => fail(&e),
    };
    let env = spec::box_env(env, &home_in_box(&user));
    // One join through the pidfd: every namespace of that process, the
    // user namespace first, or none.
    let mut all = CloneFlags::CLONE_NEWUSER
        | CloneFlags::CLONE_NEWUTS
        | CloneFlags::CLONE_NEWIPC
        | CloneFlags::CLONE_NEWPID
        | CloneFlags::CLONE_NEWNS;
    all.set(CloneFlags::CLONE_NEWNET, init.own_network());
    if let Err(e) = nix::sched::setns(init, all) {
        fail(&format!("cannot join the box: {e}; is it gone?"));
    }
    // SAFETY: `wormhole` is single-threaded, so the child inherits no
    // lock another thread held.
    #[expect(
        unsafe_code,
        reason = "only fork can put a process inside the joined PID namespace"
    )]
    let forked = unsafe { fork() };
    match forked {
        Ok(ForkResult::Parent { child }) => {
            let _quiet = ignore_terminal_signals();
            report(child)
        }
        Ok(ForkResult::Child) => {
            arm_pdeathsig();
            if let Err(e) = std::env::set_current_dir(workspace) {
                fail(&format!("cannot enter {}: {e}", workspace.display()));
            }
            // After the setns above: the filter this installs denies
            // setns.
            if let Err(e) = narrow(RunsAs::You) {
                fail(&e);
            }
            exec(command, &env)
        }
        Err(e) => fail(&format!("cannot fork into the box: {e}")),
    }
}

/// The claim ends with the launcher, so a box or its ssh-agent that
/// outlived it would run unclaimed. The parent-death signal fires when the
/// thread that forked dies, so this is sound only while `wormhole` is
/// single-threaded.
pub(crate) fn die_with_launcher(child: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    let launcher = std::process::id();
    #[expect(
        unsafe_code,
        reason = "pre_exec runs in the forked child; both calls are async-signal-safe"
    )]
    unsafe {
        child.pre_exec(move || {
            nix::sys::prctl::set_pdeathsig(Signal::SIGKILL).map_err(std::io::Error::from)?;
            // A launcher that died before the arming sends no signal.
            if nix::unistd::getppid().as_raw() as u32 != launcher {
                exit(0);
            }
            Ok(())
        });
    }
}

/// `Ctrl-C` and `Ctrl-\` reach every process in the foreground group, and
/// only the box should react. Call only after the child exists: `SIG_IGN`
/// survives `execve` and would silence the command too.
#[must_use]
pub(crate) fn ignore_terminal_signals() -> TerminalSignals {
    let ignore = SigAction::new(SigHandler::SigIgn, SaFlags::empty(), SigSet::empty());
    let mut before = Vec::new();
    for signal in [Signal::SIGINT, Signal::SIGQUIT] {
        #[expect(unsafe_code, reason = "SigIgn installs no handler code")]
        let done = unsafe { sigaction(signal, &ignore) };
        match done {
            Ok(old) => before.push((signal, old)),
            Err(e) => fail(&format!("cannot ignore {signal}: {e}")),
        }
    }
    TerminalSignals { before }
}

pub(crate) struct TerminalSignals {
    before: Vec<(Signal, SigAction)>,
}

impl Drop for TerminalSignals {
    fn drop(&mut self) {
        for (signal, old) in &self.before {
            #[expect(unsafe_code, reason = "restores the action sigaction handed back")]
            let _ = unsafe { sigaction(*signal, old) };
        }
    }
}

/// `__boxed <dir>`. The pidfile gets PID 1's host pid: `attach` enters
/// the box through its `/proc/<pid>/ns`.
pub fn boxed_child(args: &[String]) -> ! {
    let [dir] = args else {
        fail("expected the box's directory");
    };
    let dir = Path::new(dir);
    let spec = match fs::read_to_string(dir.join(SPEC))
        .map_err(|e| format!("cannot read the box spec: {e}"))
        .and_then(|text| spec::from_json(&text))
    {
        Ok(spec) => spec,
        Err(e) => fail(&e),
    };
    let own_network = spec.network == Network::Own;
    let helper = own_network
        .then(network::Helper::start)
        .transpose()
        .unwrap_or_else(|e| fail(&e));
    if let Err(e) = enter_namespaces(spec.runs_as, own_network) {
        fail(&e);
    }
    if let Some(helper) = helper
        && let Err(e) = helper.connect()
    {
        fail(&e);
    }
    // SAFETY: `wormhole` is single-threaded, so the child inherits no
    // lock another thread held.
    #[expect(
        unsafe_code,
        reason = "only fork can put a process inside the new PID namespace"
    )]
    let forked = unsafe { fork() };
    match forked {
        Ok(ForkResult::Parent { child }) => {
            if let Some(pidfile) = &spec.pidfile
                && let Err(e) = fs::read_to_string(format!("/proc/{child}/stat"))
                    .and_then(|stat| {
                        registry::start_time(&stat)
                            .ok_or_else(|| std::io::Error::other("its stat names no start time"))
                    })
                    .and_then(|started| {
                        let pid = child.as_raw().unsigned_abs();
                        fs::write(pidfile, registry::init_line(pid, started))
                    })
            {
                fail(&format!("cannot write pidfile {}: {e}", pidfile.display()));
            }
            let _quiet = ignore_terminal_signals();
            report(child)
        }
        Ok(ForkResult::Child) => {
            arm_pdeathsig();
            match box_init(&dir.join(ROOT), &spec) {}
        }
        Err(e) => fail(&format!("cannot fork the box: {e}")),
    }
}

/// No parent re-check as in `die_with_launcher`: a child in a new PID
/// namespace cannot see its parent.
fn arm_pdeathsig() {
    if let Err(e) = nix::sys::prctl::set_pdeathsig(Signal::SIGKILL) {
        fail(&format!("cannot tie the box's life to the launcher: {e}"));
    }
}

fn box_init(scratch: &Path, spec: &BoxSpec) -> Infallible {
    if let Err(e) = enter_and_pivot(scratch, &spec.ops, &spec.cwd) {
        fail(&e);
    }
    // Last, because the mounts above needed CAP_SYS_ADMIN.
    if let Err(e) = narrow(spec.runs_as) {
        fail(&e);
    }
    be_init(&spec.command, &spec.env)
}

/// The command runs as PID 1's child: as PID 1 it would reap no orphan
/// and ignore the SIGTERM `stop` sends unless it set a handler. Ends with
/// the command's status, and the kernel then ends whatever is left. The
/// terminal's own signals reach the command directly.
fn be_init(command: &[String], env: &BTreeMap<String, String>) -> ! {
    let mut caught = SigSet::empty();
    caught.add(Signal::SIGCHLD);
    caught.add(Signal::SIGTERM);
    if let Err(e) = caught.thread_block() {
        fail(&format!("cannot hold signals for the box's init: {e}"));
    }
    // SAFETY: `wormhole` is single-threaded, so the child inherits no
    // lock another thread held.
    #[expect(unsafe_code, reason = "the command must be a child of this init")]
    let command_pid = match unsafe { fork() } {
        Ok(ForkResult::Child) => {
            let _ = caught.thread_unblock();
            exec(command, env)
        }
        Ok(ForkResult::Parent { child }) => child,
        Err(e) => fail(&format!("cannot start the command: {e}")),
    };
    loop {
        if caught.wait() == Ok(Signal::SIGTERM) {
            let _ = nix::sys::signal::kill(command_pid, Signal::SIGTERM);
            continue;
        }
        // Every child that ended: two endings can arrive as one SIGCHLD.
        while let Ok(status) = waitpid(None, Some(WaitPidFlag::WNOHANG)) {
            match status {
                WaitStatus::Exited(pid, code) if pid == command_pid => exit(code),
                WaitStatus::Signaled(pid, signal, _) if pid == command_pid => {
                    exit(exit_code(WaitOutcome::Signaled(signal as i32)));
                }
                WaitStatus::StillAlive => break,
                _ => {}
            }
        }
    }
}

/// One body for PID 1, every attached session and the build: whichever
/// skipped a step would be the weaker door.
fn narrow(runs_as: RunsAs) -> Result<(), String> {
    close_inherited_files()?;
    drop_capabilities(runs_as.kept_capabilities())?;
    scope_out_the_host()?;
    crate::seccomp::narrow()
}

/// Whatever the caller's terminal or shell left open closes at the exec:
/// a stray descriptor reaches past every mount.
fn close_inherited_files() -> Result<(), String> {
    // SAFETY: close_range takes integers only; no memory is passed.
    #[expect(unsafe_code, reason = "close_range has no safe wrapper in nix")]
    let done = unsafe {
        nix::libc::syscall(
            nix::libc::SYS_close_range,
            3,
            nix::libc::c_uint::MAX,
            nix::libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if done != 0 {
        return Err(format!(
            "cannot close inherited files: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// An abstract unix socket has no path a mount could hide: the host's
/// X11, D-Bus and the like. Linux 6.12 scopes them out; an older kernel
/// enforces nothing here, and `doctor` says so. `true` when enforced.
pub(crate) fn scope_out_the_host() -> Result<bool, String> {
    use landlock::{Ruleset, RulesetAttr as _, RulesetStatus, Scope};
    let status = Ruleset::default()
        .scope(Scope::AbstractUnixSocket)
        .and_then(Ruleset::create)
        .and_then(landlock::RulesetCreated::restrict_self)
        .map_err(|e| format!("cannot scope the box with landlock: {e}"))?;
    Ok(status.ruleset == RulesetStatus::FullyEnforced)
}

/// A capability out of the bounding set cannot be regained by this
/// process or any child, and no-new-privs means no `execve` raises
/// privilege.
fn drop_capabilities(kept: u64) -> Result<(), String> {
    // Asked of the kernel, so a capability newer than this build is
    // dropped too.
    let last: u32 = fs::read_to_string("/proc/sys/kernel/cap_last_cap")
        .map_err(|e| format!("cannot read the kernel's capability count: {e}"))?
        .trim()
        .parse()
        .map_err(|e| format!("the kernel's capability count is not a number: {e}"))?;
    for capability in (0..=last).filter(|bit| kept & (1u64 << bit) == 0) {
        // SAFETY: PR_CAPBSET_DROP takes integers only; no memory is passed.
        #[expect(unsafe_code, reason = "prctl has no safe wrapper in nix")]
        let dropped = unsafe {
            nix::libc::prctl(
                nix::libc::PR_CAPBSET_DROP,
                nix::libc::c_ulong::from(capability),
                0,
                0,
                0,
            )
        };
        if dropped != 0 {
            return Err(format!(
                "cannot drop capability {capability}: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    nix::sys::prctl::set_no_new_privs().map_err(|e| format!("cannot set no-new-privs: {e}"))?;

    let status = fs::read_to_string("/proc/self/status")
        .map_err(|e| format!("cannot read the box's own status: {e}"))?;
    launch::refuse_privilege(&status, kept)
}

/// The program is looked up on the `PATH` in `env`, the box's own: this
/// process's `PATH` is still the host's.
fn exec(command: &[String], env: &BTreeMap<String, String>) -> ! {
    let Some(program) = command.first() else {
        fail("no command to exec");
    };
    let c_strings = |strings: Vec<Vec<u8>>| -> Vec<CString> {
        match strings.into_iter().map(CString::new).collect() {
            Ok(strings) => strings,
            Err(e) => fail(&format!("the command or its environment holds a NUL: {e}")),
        }
    };
    let argv = c_strings(command.iter().map(|arg| arg.as_bytes().to_vec()).collect());
    let envp = c_strings(
        env.iter()
            .map(|(name, value)| format!("{name}={value}").into_bytes())
            .collect(),
    );
    let candidates: Vec<PathBuf> = if program.contains('/') {
        vec![PathBuf::from(program)]
    } else {
        let path = env.get("PATH").map(String::as_str).unwrap_or_default();
        path.split(':')
            .map(|dir| Path::new(dir).join(program))
            .collect()
    };
    // Searches as `execvp` does.
    let mut failure = Errno::ENOENT;
    for candidate in c_strings(
        candidates
            .iter()
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .collect(),
    ) {
        match execve(&candidate, &argv, &envp) {
            Err(Errno::ENOENT | Errno::ENOTDIR) => {}
            Err(Errno::EACCES) => failure = Errno::EACCES,
            Err(other) => {
                failure = other;
                break;
            }
        }
    }
    eprintln!("wormhole: cannot start {program}: {failure}");
    exit(if failure == Errno::ENOENT { 127 } else { 126 })
}

fn report(box_init: Pid) -> ! {
    loop {
        match waitpid(box_init, None) {
            Ok(WaitStatus::Exited(_, code)) => exit(exit_code(WaitOutcome::Exited(code))),
            Ok(WaitStatus::Signaled(_, signal, _)) => {
                exit(exit_code(WaitOutcome::Signaled(signal as i32)));
            }
            Ok(_) => {}
            Err(nix::errno::Errno::EINTR) => {}
            Err(e) => fail(&format!("cannot wait for the box: {e}")),
        }
    }
}

fn wait_outcome(status: std::process::ExitStatus) -> WaitOutcome {
    match (status.code(), status.signal()) {
        (Some(code), _) => WaitOutcome::Exited(code),
        (None, Some(signal)) => WaitOutcome::Signaled(signal),
        (None, None) => WaitOutcome::Exited(1),
    }
}

fn enter_namespaces(runs_as: RunsAs, own_network: bool) -> Result<(), String> {
    let uid = nix::unistd::getuid().as_raw();
    let gid = nix::unistd::getgid().as_raw();
    let mut flags = CloneFlags::CLONE_NEWUSER
        | CloneFlags::CLONE_NEWUTS
        | CloneFlags::CLONE_NEWIPC
        | CloneFlags::CLONE_NEWPID;
    flags.set(CloneFlags::CLONE_NEWNET, own_network);
    unshare(flags)
        .map_err(|e| format!("cannot make the box's namespaces: {e}; run `wormhole doctor`"))?;
    write("/proc/self/setgroups", "deny")?;
    write("/proc/self/uid_map", &runs_as.id_map(uid))?;
    write("/proc/self/gid_map", &runs_as.id_map(gid))?;
    nix::unistd::sethostname(BOX_HOSTNAME).map_err(|e| format!("cannot set hostname: {e}"))
}

fn resolver(dns: Option<IpAddr>, network: Network) -> Result<mount_plan::Resolver, String> {
    match mount_plan::named_resolver(dns, network) {
        Some(dns) => Ok(mount_plan::Resolver::Named(dns)),
        None => fs::canonicalize("/etc/resolv.conf")
            .map(mount_plan::Resolver::Host)
            .map_err(|e| {
                format!("the host has no readable /etc/resolv.conf ({e}); set [access] dns")
            }),
    }
}

fn enter_and_pivot(scratch: &Path, ops: &[MountOp], cwd: &Path) -> Result<(), String> {
    unshare(CloneFlags::CLONE_NEWNS)
        .map_err(|e| format!("unshare(mount) failed: {e}; run `wormhole doctor`"))?;
    make_host_mounts_private()?;
    for op in ops {
        apply(scratch, op)?;
    }
    pivot(scratch)?;
    assert_no_unplanned_rw_mount(ops)?;
    std::env::set_current_dir(cwd).map_err(|e| format!("cannot enter {}: {e}", cwd.display()))
}

/// A launch assertion: the kernel's mount table, read after the pivot.
fn assert_no_unplanned_rw_mount(ops: &[MountOp]) -> Result<(), String> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|e| format!("cannot read the box's own mount table: {e}"))?;
    let planned: Vec<&Path> = ops.iter().filter_map(MountOp::mount_point).collect();
    launch::refuse_unplanned_rw_mounts(&mountinfo, &planned)
}

/// Reports what the host says each path really is, so a symlink cannot
/// smuggle in a target. The plan decides whether the grant is allowed.
/// A relative path is in the workspace, and skipped when the workspace
/// lacks it: one role serves many workspaces.
fn resolve_grants(
    workspace: &Path,
    paths: &[String],
    rw: bool,
) -> Result<Vec<mount_plan::Grant>, String> {
    let mut grants = Vec::with_capacity(paths.len());
    for path in paths {
        let requested = workspace.join(path);
        let resolved = match fs::canonicalize(&requested) {
            Ok(resolved) => resolved,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && Path::new(path).is_relative() => {
                continue;
            }
            Err(e) => return Err(format!("cannot resolve grant {path}: {e}")),
        };
        grants.push(mount_plan::Grant {
            target: requested.clone(),
            requested,
            resolved,
            rw,
        });
    }
    Ok(grants)
}

fn current_user() -> Result<User, String> {
    let uid = nix::unistd::getuid();
    let gid = nix::unistd::getgid();
    let name = nix::unistd::User::from_uid(uid)
        .map_err(|e| format!("cannot look up user {uid}: {e}"))?
        .ok_or_else(|| format!("no passwd entry for uid {uid}"))?
        .name;
    Ok(User {
        name,
        uid: uid.as_raw(),
        gid: gid.as_raw(),
    })
}

/// Nothing built inside the box may propagate back to the host.
fn make_host_mounts_private() -> Result<(), String> {
    mount(
        None::<&str>,
        "/",
        None::<&str>,
        MsFlags::MS_REC | MsFlags::MS_PRIVATE,
        None::<&str>,
    )
    .map_err(|e| format!("cannot make mounts private: {e}"))
}

/// Every path made in the root goes through `Confined`: the image and
/// the home are the agent's, and before the pivot a link in either would
/// resolve against the host.
fn apply(scratch: &Path, op: &MountOp) -> Result<(), String> {
    if matches!(op, MountOp::TmpfsRoot) {
        return mount_tmpfs(scratch, 0o755);
    }
    let root = Confined::as_root(scratch)?;
    match op {
        MountOp::TmpfsRoot => Ok(()),
        MountOp::Tmpfs { target, mode } => mount_tmpfs(&procfd(&root.make_dir(target)?), *mode),
        MountOp::File { target, content } => root.write(target, content.as_bytes(), 0o644),
        MountOp::TmpfsFrom {
            target,
            image,
            mode,
        } => {
            mount_tmpfs(&procfd(&root.make_dir(target)?), *mode)?;
            match Confined::as_root(image)?.dir(target)? {
                Some(seed) => copy_into(&seed, &root.handle(target)?),
                None => Ok(()),
            }
        }
        MountOp::Bind { source, target, rw } => bind(&root, source, target, *rw),
        MountOp::Device { path } => bind(&root, path, path, true),
        MountOp::Proc { target } => mount(
            Some("proc"),
            &procfd(&root.make_dir(target)?),
            Some("proc"),
            MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC,
            None::<&str>,
        )
        .map_err(|e| format!("cannot mount proc on {}: {e}", target.display())),
        // `newinstance` keeps the host's terminals out; `ptmxmode` lets
        // an unprivileged user open new ones through `pts/ptmx`.
        MountOp::DevPts { target } => mount(
            Some("devpts"),
            &procfd(&root.make_dir(target)?),
            Some("devpts"),
            MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC,
            Some("newinstance,ptmxmode=0666,mode=0620"),
        )
        .map_err(|e| format!("cannot mount devpts on {}: {e}", target.display())),
        MountOp::Symlink { link, to } => root.link(link, &to.display().to_string()),
        MountOp::Mirror { image, dir, except } => mirror(&root, image, dir, except),
    }
}

/// `cp` is another process, so it is handed descriptors it inherits:
/// ours close on exec.
fn copy_into(from: &OwnedFd, to: &OwnedFd) -> Result<(), String> {
    let inherited = |fd: &OwnedFd| nix::unistd::dup(fd).map_err(|e| format!("cannot dup: {e}"));
    let (from, to) = (inherited(from)?, inherited(to)?);
    let copied = Command::new("cp")
        .args(["--archive", "--reflink=auto"])
        .arg(procfd(&from).join("."))
        .arg(procfd(&to))
        .status()
        .map_err(|e| format!("cannot run cp: {e}"))?;
    if copied.success() {
        Ok(())
    } else {
        Err(format!(
            "cannot seed a writable directory: cp exited {}",
            copied.code().unwrap_or(-1)
        ))
    }
}

/// Binds the image's entries in `dir` read-only at the same place in the
/// root. A `dir` the image reaches through a symlink is skipped: following
/// one here would read the host, not the image.
fn mirror(root: &Confined, image: &Path, dir: &Path, except: &[OsString]) -> Result<(), String> {
    let mut source = image.to_owned();
    for part in dir.components().skip(1) {
        source.push(part);
        match fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_dir() => {}
            _ => return Ok(()),
        }
    }
    root.make_dir(dir)?;
    let entries =
        fs::read_dir(&source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        let name = entry.file_name();
        if except.contains(&name) {
            continue;
        }
        let from = entry.path();
        let to = dir.join(&name);
        let kind = entry
            .file_type()
            .map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        if kind.is_symlink() {
            let link =
                fs::read_link(&from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
            root.link(&to, &link.display().to_string())?;
        } else {
            bind(root, &from, &to, false)?;
        }
    }
    Ok(())
}

/// Mounts on descriptors, never on names: the mount point was resolved
/// once, inside the root, and the source once, refusing any link.
fn bind(root: &Confined, source: &Path, target: &Path, rw: bool) -> Result<(), String> {
    let failed = |e: std::io::Error| {
        format!(
            "cannot bind {} -> {}: {e}",
            source.display(),
            target.display()
        )
    };
    let opened = crate::tree::open_source(source)?;
    let tree = crate::tree::clone(&opened).map_err(failed)?;
    if !rw {
        crate::tree::make_read_only(&tree).map_err(failed)?;
    }
    let is_dir = nix::sys::stat::fstat(&opened)
        .map_err(|e| failed(e.into()))?
        .st_mode
        & nix::libc::S_IFMT
        == nix::libc::S_IFDIR;
    let point = if is_dir {
        root.make_dir(target)?
    } else {
        root.make_file(target)?
    };
    crate::tree::attach(&tree, &point).map_err(failed)
}

fn mount_tmpfs(target: &Path, mode: u32) -> Result<(), String> {
    mount(
        Some("tmpfs"),
        target,
        Some("tmpfs"),
        MsFlags::empty(),
        Some(format!("mode={mode:o}").as_str()),
    )
    .map_err(|e| format!("cannot mount tmpfs on {}: {e}", target.display()))
}

fn pivot(new_root: &Path) -> Result<(), String> {
    nix::unistd::chdir(new_root).map_err(|e| format!("cannot chdir to new root: {e}"))?;
    nix::unistd::pivot_root(".", ".").map_err(|e| format!("pivot_root failed: {e}"))?;
    umount2(".", MntFlags::MNT_DETACH).map_err(|e| format!("cannot detach old root: {e}"))?;
    nix::unistd::chdir("/").map_err(|e| format!("cannot chdir to /: {e}"))
}

fn write(path: &str, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|e| format!("cannot write {path}: {e}"))
}

/// Exit 125: what `env` and `docker run` use for "the tool failed, not
/// your command".
fn fail(message: &str) -> ! {
    eprintln!("wormhole: {message}");
    exit(125)
}

/// `_exit`, never `exit`: after the fork two processes share one set of
/// buffers, and neither may flush what the other wrote.
fn exit(code: i32) -> ! {
    #[expect(unsafe_code, reason = "_exit is the only exit that flushes nothing")]
    unsafe {
        nix::libc::_exit(code)
    }
}
