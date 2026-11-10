//! `Namespaces` boundary: run a command in fresh user, mount, UTS, and
//! PID namespaces, pivoted into a root built from the mount plan.
//! Decisions live in `wormhole_core`; this module only performs them.
//!
//! Three processes: the launcher spawns `__boxed`, which unshares the
//! user, UTS and PID namespaces and forks. That fork is the box's PID 1:
//! it unshares the mount namespace, builds the root, pivots into it, and
//! becomes the command. `__boxed` only waits and reports how the box
//! ended.
//!
//! Why the fork. `unshare` grants capabilities to the calling process
//! only, and an `execve` by a non-root user drops them, so every mount
//! must happen in a process that has not exec'd since the unshare. And
//! `proc` shows the PID namespace of whoever mounts it, while
//! `unshare(CLONE_NEWPID)` puts only the caller's *children* in the new
//! one. PID 1 doing all of it satisfies both at once.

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
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{ForkResult, Pid, execve, fork};
use wormhole_core::ca;
use wormhole_core::launch;
use wormhole_core::limits_cgroup;
use wormhole_core::mount_plan::{self, BOX_HOSTNAME, MountOp, Root, User, home_in_box};
use wormhole_core::run::{RootMode, WaitOutcome, exit_code};
use wormhole_core::spec::{self, BoxSpec, RunsAs, Start};

use crate::confined::{Confined, procfd};

/// What `__boxed` reads, in the directory it is handed.
const SPEC: &str = "spec.json";
/// Where the box's root is assembled, in that same directory.
const ROOT: &str = "root";

/// Turns what a start asks for into what the box's PID 1 is told. Every
/// host path is resolved here, on the host, so a refusal costs nothing:
/// no root has been copied and no process spawned.
pub fn plan(start: &Start) -> Result<BoxSpec, String> {
    let user = current_user()?;
    let home = home_in_box(&user);
    let mut grants = resolve_grants(&start.grants)?;
    if let Some(ca) = &start.ca {
        let real =
            fs::canonicalize(ca).map_err(|e| format!("cannot resolve the CA bundle {ca}: {e}"))?;
        grants.push(mount_plan::Grant::bound(real, ca::CA_BUNDLE_IN_BOX, false));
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
        &resolver(start.dns)?,
    )
    .map_err(|e| format!("mount plan refused: {e}"))?;
    Ok(BoxSpec {
        ops,
        runs_as: RunsAs::You,
        env: spec::box_env(start.env.clone(), &home),
        cwd: start.workspace.clone(),
        command: start.command.clone(),
        pidfile: Some(start.pidfile.clone()),
    })
}

/// Runs a planned box and returns the exit code to report.
pub fn run(spec: &BoxSpec, limits: &limits_cgroup::Limits) -> Result<i32, String> {
    let (mut child, _dir) = boxed(spec)?;
    // The box goes in the cgroup, this process does not: an OOM kill must
    // take the box and leave the thing that reports how it died.
    let cgroup = limited_cgroup(limits)?;
    if let Some(cgroup) = &cgroup {
        start_inside(&mut child, cgroup)?;
    }
    let mut child = child
        .spawn()
        .map_err(|e| format!("cannot spawn the box: {e}"))?;
    let _quiet = ignore_terminal_signals();
    let ended = child.wait();
    if let Some(cgroup) = &cgroup {
        let _ = fs::remove_dir(cgroup);
    }
    ended
        .map(|status| exit_code(wait_outcome(status)))
        .map_err(|e| format!("cannot wait for the box: {e}"))
}

/// Runs the manifest's build script inside the image being built, as root
/// in the box. Nothing of yours is mounted while it runs.
///
/// `artifacts` are files the host already fetched and proved, each bound
/// read-only where the recipe said. `ca` is the host's bundle, for a
/// network that intercepts TLS.
pub fn build(
    image: &Path,
    script: &str,
    dns: Option<IpAddr>,
    artifacts: &[(String, String)],
    ca: Option<String>,
) -> Result<(), String> {
    let mut bound: Vec<(PathBuf, PathBuf)> = artifacts
        .iter()
        .map(|(source, target)| (PathBuf::from(source), PathBuf::from(target)))
        .collect();
    let mut env = BTreeMap::new();
    if let Some(ca) = &ca {
        // Beside the scratch, never over the image's own bundle: `apk add
        // ca-certificates` writes that one while the build runs.
        bound.push((PathBuf::from(ca), PathBuf::from(ca::CA_BUNDLE_IN_BUILD)));
        env.extend(
            ca::readers_pointing_at(ca::CA_BUNDLE_IN_BUILD)
                .map(|(name, bundle)| (name.to_owned(), bundle)),
        );
    }
    let spec = BoxSpec {
        ops: mount_plan::build_ops(image, &resolver(dns)?, &bound),
        runs_as: RunsAs::Root,
        env: spec::box_env(env, Path::new("/root")),
        cwd: PathBuf::from("/"),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        pidfile: None,
    };
    // Terminal signals stay on: Ctrl-C ends this process, and the build
    // box with it.
    let (mut child, _dir) = boxed(&spec)?;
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

/// `wormhole __boxed <dir>`, ready to spawn, and the private directory it
/// reads its spec from and assembles its root in. The directory goes when
/// the handle does.
fn boxed(spec: &BoxSpec) -> Result<(Command, tempfile::TempDir), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    let dir = tempfile::tempdir().map_err(|e| format!("cannot create the box's directory: {e}"))?;
    let text = spec::to_json(spec)?;
    fs::create_dir(dir.path().join(ROOT))
        .and_then(|()| fs::write(dir.path().join(SPEC), text))
        .map_err(|e| format!("cannot write the box spec: {e}"))?;
    let mut child = Command::new(exe);
    child.arg("__boxed").arg(dir.path());
    die_with_launcher(&mut child);
    Ok((child, dir))
}

/// Joins a running box through its PID 1's namespaces and runs a command
/// inside: a second terminal into the same box. `env` is what the session
/// declares; the box's own names are added here.
pub fn attach(init: u32, workspace: &Path, command: &[String], env: BTreeMap<String, String>) -> ! {
    let user = match current_user() {
        Ok(user) => user,
        Err(e) => fail(&e),
    };
    let env = spec::box_env(env, &home_in_box(&user));
    // All four handles are opened before the first setns: after joining
    // the mount namespace this `/proc` is the box's, and after joining
    // the pid namespace these paths name someone else entirely.
    let handles: Vec<(fs::File, CloneFlags)> = [
        ("user", CloneFlags::CLONE_NEWUSER),
        ("uts", CloneFlags::CLONE_NEWUTS),
        ("pid", CloneFlags::CLONE_NEWPID),
        ("mnt", CloneFlags::CLONE_NEWNS),
    ]
    .into_iter()
    .map(|(name, flag)| {
        let path = format!("/proc/{init}/ns/{name}");
        match fs::File::open(&path) {
            Ok(file) => (file, flag),
            Err(e) => fail(&format!("cannot open {path}: {e}; is the box gone?")),
        }
    })
    .collect();
    // The user namespace comes first: owning it is what authorizes
    // joining the others.
    for (handle, flag) in &handles {
        if let Err(e) = nix::sched::setns(handle, *flag) {
            fail(&format!("cannot join the box's {flag:?}: {e}"));
        }
    }
    // Only children enter the joined pid namespace, so the command needs
    // its own process, and someone must stay outside to report how it went.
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
            // The session dies with the `wormhole attach` that opened it.
            arm_pdeathsig();
            if let Err(e) = std::env::set_current_dir(workspace) {
                fail(&format!("cannot enter {}: {e}", workspace.display()));
            }
            // The same narrowing the box's PID 1 went through, after the
            // setns above, which needed the caller whole.
            if let Err(e) = narrow_to_agent() {
                fail(&e);
            }
            exec(command, &env)
        }
        Err(e) => fail(&format!("cannot fork into the box: {e}")),
    }
}

/// Ties a spawned child's life to this process's: when `wormhole` dies —
/// the terminal closed, an OOM kill, a `kill` — the child gets `SIGKILL`
/// rather than living on.
///
/// This is what makes the one-process-per-box claim survive the launcher
/// being killed. The `flock` a box holds ends with `wormhole`, so a
/// launcher killed while the box ran used to leave the agent running,
/// detached, over the live workspace — and a second `wormhole box` then
/// opened the same home behind it, two agents writing one history, which
/// is the exact corruption the lock exists to prevent.
///
/// The parent-death signal is delivered on the death of the thread that
/// forked, so it is only sound because `wormhole` is single-threaded. The
/// child re-checks its parent after arming the signal, closing the race
/// where the launcher dies in the window between the fork and the arming.
fn die_with_launcher(child: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    let launcher = std::process::id();
    #[expect(
        unsafe_code,
        reason = "pre_exec runs in the forked child; both calls are async-signal-safe"
    )]
    unsafe {
        child.pre_exec(move || {
            nix::sys::prctl::set_pdeathsig(Signal::SIGKILL).map_err(std::io::Error::from)?;
            // The launcher may already be gone; then the signal will never
            // come, so leave now rather than run on as an orphan.
            if nix::unistd::getppid().as_raw() as u32 != launcher {
                exit(0);
            }
            Ok(())
        });
    }
}

/// The terminal sends `Ctrl-C` and `Ctrl-\` to every process in the
/// foreground group, and the box is the only one that should react: if
/// the processes waiting on it died, the shell would take the prompt back
/// while the box still owned the terminal. Installed only after the child
/// exists, because `SIG_IGN` survives `execve` and would otherwise
/// silence the command too. Dropping the guard restores the old handlers,
/// for a waiter that goes on living — the panel.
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

/// What the terminal signals did before they were ignored.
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

/// `__boxed <dir>`: unshares the namespaces and forks the box's PID 1,
/// then waits for it and reports how it ended. The parent records PID 1's
/// host pid when asked: `attach` enters the box through its
/// `/proc/<pid>/ns`.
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
    if let Err(e) = enter_namespaces(spec.runs_as) {
        fail(&e);
    }
    // Nothing to inherit but the namespaces: `wormhole` is single-threaded
    // by design, so this fork holds no lock and no half-written buffer.
    #[expect(
        unsafe_code,
        reason = "only fork can put a process inside the new PID namespace"
    )]
    let forked = unsafe { fork() };
    match forked {
        Ok(ForkResult::Parent { child }) => {
            if let Some(pidfile) = &spec.pidfile
                && let Err(e) = fs::write(pidfile, child.as_raw().to_string())
            {
                fail(&format!("cannot write pidfile {}: {e}", pidfile.display()));
            }
            let _quiet = ignore_terminal_signals();
            report(child)
        }
        Ok(ForkResult::Child) => {
            // PID 1 dies with the process waiting on it, which itself dies
            // with the launcher: a killed launcher takes the whole box down.
            arm_pdeathsig();
            match box_init(&dir.join(ROOT), &spec) {}
        }
        Err(e) => fail(&format!("cannot fork the box: {e}")),
    }
}

/// Arms `SIGKILL` on the death of this process's parent, for a forked
/// child that has entered a new PID namespace and so cannot see its parent
/// to re-check the race. The parent it depends on lives for the box's
/// whole life by construction, so the only way to lose the signal is the
/// launcher dying in the fork's first instants — far narrower than the
/// unconditional orphan this replaces.
fn arm_pdeathsig() {
    if let Err(e) = nix::sys::prctl::set_pdeathsig(Signal::SIGKILL) {
        fail(&format!("cannot tie the box's life to the launcher: {e}"));
    }
}

/// PID 1 inside the box: own mount namespace, planned root, then become
/// the command.
fn box_init(scratch: &Path, spec: &BoxSpec) -> Infallible {
    if let Err(e) = enter_and_pivot(scratch, &spec.ops, &spec.cwd) {
        fail(&e);
    }
    // Last, because the mounts above needed CAP_SYS_ADMIN and nothing
    // after this point needs any capability at all. The build keeps its
    // own: `apk` needs CAP_CHOWN, CAP_FOWNER and CAP_MKNOD to unpack, and
    // that box holds nothing of yours.
    if spec.runs_as == RunsAs::You
        && let Err(e) = narrow_to_agent()
    {
        fail(&e);
    }
    exec(&spec.command, &spec.env)
}

/// Everything that stands between the box's setup and the agent: drop
/// every capability, forbid regaining privilege, and narrow the kernel
/// surface with seccomp. One body, because a session that skipped any of
/// the three would be a weaker box wearing the same banner — which is
/// exactly what `attach` was before it called this too.
fn narrow_to_agent() -> Result<(), String> {
    drop_all_capabilities()?;
    crate::seccomp::narrow()
}

/// Empties the capability bounding set and sets no-new-privs, then proves
/// both from the box's own `/proc/self/status`. A capability out of the
/// bounding set cannot be regained by this process or any child, and
/// no-new-privs means no `execve` raises privilege.
fn drop_all_capabilities() -> Result<(), String> {
    // The kernel's own answer, so a capability added after this build is
    // dropped too rather than left behind by a stale constant.
    let last: i32 = fs::read_to_string("/proc/sys/kernel/cap_last_cap")
        .map_err(|e| format!("cannot read the kernel's capability count: {e}"))?
        .trim()
        .parse()
        .map_err(|e| format!("the kernel's capability count is not a number: {e}"))?;
    for capability in 0..=last {
        #[expect(unsafe_code, reason = "prctl has no safe wrapper in nix")]
        let dropped = unsafe {
            nix::libc::prctl(
                nix::libc::PR_CAPBSET_DROP,
                nix::libc::c_ulong::try_from(capability).unwrap_or(0),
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
    launch::refuse_capabilities(&status)
}

/// Becomes the command, under exactly `env`. The program is looked up on
/// the `PATH` in `env`, the box's own: this process's still names the
/// host's filesystem.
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
    // As `execvp` searches: a miss moves on, a file that may not be run is
    // remembered and the search goes on, anything else ends it.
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

/// Turns the box's wait status into our exit code.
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

fn enter_namespaces(runs_as: RunsAs) -> Result<(), String> {
    let uid = nix::unistd::getuid().as_raw();
    let gid = nix::unistd::getgid().as_raw();
    let flags = CloneFlags::CLONE_NEWUSER | CloneFlags::CLONE_NEWUTS | CloneFlags::CLONE_NEWPID;
    unshare(flags)
        .map_err(|e| format!("unshare(user, uts, pid) failed: {e}; run `wormhole doctor`"))?;
    write("/proc/self/setgroups", "deny")?;
    write("/proc/self/uid_map", &runs_as.id_map(uid))?;
    write("/proc/self/gid_map", &runs_as.id_map(gid))?;
    nix::unistd::sethostname(BOX_HOSTNAME).map_err(|e| format!("cannot set hostname: {e}"))
}

/// Makes the box's cgroup, with the manifest's limits already in it.
/// `None` when the manifest asks for none.
///
/// Refuses rather than warns: a box told to cap its memory that silently
/// did not is the failure this exists to prevent.
///
/// The cgroup is a child of our own, the only place an unprivileged
/// process may make one. Its parent must delegate the controllers first,
/// or the child's limit files are simply absent.
fn limited_cgroup(limits: &limits_cgroup::Limits) -> Result<Option<PathBuf>, String> {
    let files = limits.files().map_err(|e| e.to_string())?;
    if files.is_empty() {
        return Ok(None);
    }
    // `0::/user.slice/...` is the v2 line, and on a v2-only host the only
    // line.
    let own = fs::read_to_string("/proc/self/cgroup")
        .map_err(|e| format!("cannot read this process's cgroup: {e}"))?
        .lines()
        .find_map(|line| line.strip_prefix("0::").map(str::to_owned))
        .ok_or_else(|| {
            "[limits] needs cgroup v2 and this host has no unified hierarchy; run `wormhole doctor`"
                .to_owned()
        })?;
    let parent = PathBuf::from("/sys/fs/cgroup").join(own.trim_start_matches('/'));

    // Before the directory: once the parent has a child the kernel
    // refuses the change.
    let wanted = limits.controllers();
    let enable: String = wanted.iter().map(|c| format!("+{c} ")).collect();
    fs::write(parent.join("cgroup.subtree_control"), enable.trim_end()).map_err(|e| {
        format!(
            "cannot delegate {} to {}: {e}; cgroup v2 delegation is what [limits] needs",
            wanted.join(", "),
            parent.display()
        )
    })?;

    let group = parent.join(format!("wormhole-{}", std::process::id()));
    fs::create_dir_all(&group).map_err(|e| format!("cannot create {}: {e}", group.display()))?;
    for (file, content) in files {
        fs::write(group.join(file), &content)
            .map_err(|e| format!("cannot write {file} = {content}: {e}"))?;
    }
    Ok(Some(group))
}

/// Puts the child in the cgroup before it runs anything, so nothing it
/// forks can start outside the limits.
fn start_inside(child: &mut Command, cgroup: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt as _;
    let procs = CString::new(cgroup.join("cgroup.procs").as_os_str().as_bytes())
        .map_err(|e| format!("cannot name the box's cgroup: {e}"))?;
    #[expect(
        unsafe_code,
        reason = "pre_exec runs in the forked child; open and write are async-signal-safe"
    )]
    unsafe {
        child.pre_exec(move || {
            use nix::fcntl::{OFlag, open};
            use nix::sys::stat::Mode;
            // `0` is "the process writing this".
            let file = open(procs.as_c_str(), OFlag::O_WRONLY, Mode::empty())?;
            nix::unistd::write(&file, b"0")?;
            Ok(())
        });
    }
    Ok(())
}

/// The named resolver, or the host's own `resolv.conf` with its symlink
/// followed. A host without one is refused: a box on the host's network
/// with no resolver would fail every lookup and blame the network.
fn resolver(dns: Option<std::net::IpAddr>) -> Result<mount_plan::Resolver, String> {
    match dns {
        Some(dns) => Ok(mount_plan::Resolver::Named(dns)),
        None => fs::canonicalize("/etc/resolv.conf")
            .map(mount_plan::Resolver::Host)
            .map_err(|e| {
                format!("the host has no readable /etc/resolv.conf ({e}); set [access] dns")
            }),
    }
}

/// Own mount namespace, every op applied into `scratch`, pivot into it,
/// then stand in `cwd`. The one path both boxes take.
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

/// The kernel's own mount table, read back after the pivot.
fn assert_no_unplanned_rw_mount(ops: &[MountOp]) -> Result<(), String> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|e| format!("cannot read the box's own mount table: {e}"))?;
    let planned: Vec<&Path> = ops.iter().filter_map(MountOp::mount_point).collect();
    launch::refuse_unplanned_rw_mounts(&mountinfo, &planned)
}

/// A granted path is bound read-write at the same path inside the box.
/// The plan decides whether that is allowed; here we only report what the
/// host says the path really is, so a symlink cannot smuggle in a target.
fn resolve_grants(requested: &[String]) -> Result<Vec<mount_plan::Grant>, String> {
    requested
        .iter()
        .map(|path| {
            let requested = PathBuf::from(path);
            // A path the plan will reject anyway is passed through
            // untouched, so its own error is the one the user reads.
            let resolved = if requested.is_absolute() {
                fs::canonicalize(&requested)
                    .map_err(|e| format!("cannot resolve grant {path}: {e}"))?
            } else {
                requested.clone()
            };
            Ok(mount_plan::Grant {
                target: requested.clone(),
                requested,
                resolved,
                rw: true,
            })
        })
        .collect()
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
/// the kept home are the agent's, and before the pivot a link in either
/// would otherwise resolve against the host.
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

/// The image's entries in `dir`, bound read-only into the writable layer
/// at the same place in the root. A `dir` the image reaches through a
/// symlink lends nothing: following one here would read the host, not the
/// image.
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

/// Mounts on the descriptor of the mount point, never on its name: the
/// name was resolved once, inside the root, and is not resolved again.
fn bind(root: &Confined, source: &Path, target: &Path, rw: bool) -> Result<(), String> {
    let point = if source.is_dir() {
        root.make_dir(target)?
    } else {
        root.make_file(target)?
    };
    mount(
        Some(source),
        &procfd(&point),
        None::<&str>,
        MsFlags::MS_BIND | MsFlags::MS_REC,
        None::<&str>,
    )
    .map_err(|e| {
        format!(
            "cannot bind {} -> {}: {e}",
            source.display(),
            target.display()
        )
    })?;
    if rw {
        Ok(())
    } else {
        // Opened again: the first descriptor is what the bind covered.
        remount_ro(&procfd(&root.handle(target)?), target)
    }
}

/// Read-only remount of a bind. The kernel refuses to drop flags a less
/// privileged userns inherited, so every flag the mount already carries
/// must be repeated alongside MS_RDONLY.
fn remount_ro(mounted: &Path, target: &Path) -> Result<(), String> {
    use nix::sys::statvfs::{FsFlags, statvfs};

    let held = statvfs(mounted)
        .map_err(|e| format!("cannot statvfs {}: {e}", target.display()))?
        .flags();
    // musl's statvfs has no ST_RELATIME bit, so nix omits the constant
    // there; the box binary only needs it on the glibc host.
    #[cfg(target_env = "gnu")]
    const RELATIME: &[(FsFlags, MsFlags)] = &[(FsFlags::ST_RELATIME, MsFlags::MS_RELATIME)];
    #[cfg(not(target_env = "gnu"))]
    const RELATIME: &[(FsFlags, MsFlags)] = &[];

    let mut flags = MsFlags::MS_BIND | MsFlags::MS_REMOUNT | MsFlags::MS_RDONLY;
    for &(fs_flag, ms_flag) in [
        (FsFlags::ST_NOSUID, MsFlags::MS_NOSUID),
        (FsFlags::ST_NODEV, MsFlags::MS_NODEV),
        (FsFlags::ST_NOEXEC, MsFlags::MS_NOEXEC),
        (FsFlags::ST_NOATIME, MsFlags::MS_NOATIME),
        (FsFlags::ST_NODIRATIME, MsFlags::MS_NODIRATIME),
    ]
    .iter()
    .chain(RELATIME)
    {
        if held.contains(fs_flag) {
            flags |= ms_flag;
        }
    }
    mount(None::<&str>, mounted, None::<&str>, flags, None::<&str>)
        .map_err(|e| format!("cannot remount {} read-only: {e}", target.display()))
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

/// Anything wormhole itself could not do: exit 125, the code `env` and
/// `docker run` use for "the tool failed, not your command".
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
