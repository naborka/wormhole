//! Tests that need a kernel with unprivileged user namespaces:
//! `cargo test -p wormhole --features kernel-tests`. Every box here is a real
//! `wormhole box`, started from an image built out of the host's own tools.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use crate::common::sandbox::{Base, Sandbox, stderr, stdout, write_manifest};
use crate::common::{one_image, rootfs_with};

/// What the test image holds, under `/bin`.
const TOOLS: &[&str] = &[
    "sh", "true", "false", "sleep", "id", "ls", "cat", "touch", "head", "uname", "unshare", "grep",
];

/// Printed by a box's script before its own output, so a test reads what
/// the command said and not what `wormhole box` said first.
const MARK: &str = "--box--";

/// A sandbox whose workspace has a built image, and the ways a test runs
/// a box from it.
struct RealBox {
    sandbox: Sandbox,
}

impl RealBox {
    /// `manifest` follows the `[image]` keys.
    fn new(manifest: &str) -> Self {
        let sandbox = Sandbox::new();
        built_from(&sandbox, manifest);
        RealBox { sandbox }
    }

    fn workspace(&self) -> &Path {
        self.sandbox.workspace()
    }

    fn image(&self) -> PathBuf {
        one_image(self.sandbox.data())
    }

    fn wormhole(&self, args: &[&str]) -> Command {
        self.sandbox.command(args)
    }

    /// The manifest again, with the same `[image]` and `manifest` after it:
    /// what follows `[image]` is not in its digest, so nothing is rebuilt.
    fn rewrite(&self, manifest: &str) {
        let (tarball, digest) = image_tarball();
        write_manifest(self.workspace(), &Base::file(tarball, digest), manifest);
    }

    /// `wormhole box <args> -- <command>`.
    fn exec(&self, args: &[&str], command: &[&str]) -> Output {
        self.wormhole(&["box"])
            .args(args)
            .arg("--")
            .args(command)
            .output()
            .expect("wormhole should spawn")
    }

    fn run(&self, args: &[&str], script: &str) -> Output {
        self.exec(args, &["/bin/sh", "-c", script])
    }

    /// Everything a successful start printed, wormhole's own lines too.
    fn said(&self, args: &[&str], script: &str) -> String {
        let output = self.run(args, script);
        assert!(output.status.success(), "{}", stderr(&output));
        stdout(&output)
    }

    /// What the script itself printed, trimmed.
    fn out(&self, script: &str) -> String {
        after_mark(&self.said(&[], &format!("echo {MARK}; {script}")))
    }

    fn code(&self, command: &[&str]) -> Option<i32> {
        self.exec(&[], command).status.code()
    }

    /// Starts a box whose script begins with `echo ready`, and returns
    /// once it has said so.
    fn spawn(&self, args: &[&str], script: &str) -> Child {
        let mut child = self
            .wormhole(&["box"])
            .args(args)
            .args(["--", "/bin/sh", "-c", script])
            .stdout(Stdio::piped())
            .spawn()
            .expect("wormhole should spawn");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let ready = stdout
            .lines()
            .map_while(Result::ok)
            .any(|line| line.trim() == "ready");
        assert!(ready, "the box never said ready");
        child
    }

    fn attach(&self, name: &str, script: &str) -> Output {
        self.wormhole(&["attach", name, "--", "sh", "-c", script])
            .output()
            .expect("attach should run")
    }

    /// What a script run in a session printed, trimmed.
    fn attached(&self, name: &str, script: &str) -> String {
        let output = self.attach(name, &format!("echo {MARK}; {script}"));
        assert!(output.status.success(), "{}", stderr(&output));
        after_mark(&stdout(&output))
    }
}

fn after_mark(said: &str) -> String {
    said.split_once(&format!("{MARK}\n"))
        .unwrap_or_else(|| panic!("the script never ran:\n{said}"))
        .1
        .trim()
        .to_owned()
}

/// The test image's tarball and digest, made once for every test.
fn image_tarball() -> &'static (String, String) {
    static TARBALL: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    TARBALL.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temp dir").keep();
        rootfs_with(&dir, TOOLS)
    })
}

/// The same tools and curl, for the one test that needs a socket client:
/// curl's libraries would slow every other box.
fn curl_tarball() -> &'static (String, String) {
    static TARBALL: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    TARBALL.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temp dir").keep();
        rootfs_with(&dir, &[TOOLS, &["curl"]].concat())
    })
}

/// The same tools and the agent's client, for the one test of a lent key.
fn ssh_add_tarball() -> &'static (String, String) {
    static TARBALL: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    TARBALL.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temp dir").keep();
        rootfs_with(&dir, &[TOOLS, &["ssh-add"]].concat())
    })
}

fn signal(child: &Child, signal: nix::sys::signal::Signal) {
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).expect("pid fits"));
    nix::sys::signal::kill(pid, signal).expect("the signal should be deliverable");
}

#[test]
fn the_commands_exit_code_is_wormholes() {
    let real = RealBox::new("");
    for (command, code) in [
        (&["sh", "-c", "exit 7"][..], 7),
        (&["/no/such/binary"], 127),
        (&["no-such-binary"], 127),
    ] {
        assert_eq!(real.code(command), Some(code), "{command:?}");
    }
}

/// The command is not the orphan's parent: only the box's PID 1 can reap it.
#[test]
fn an_orphan_is_reaped_while_the_command_runs() {
    let told = RealBox::new("").out(
        "( sh -c 'echo $$ > /tmp/orphan; exec sleep 0.1' & ); \
         while [ ! -s /tmp/orphan ]; do sleep 0.01; done; read orphan < /tmp/orphan; \
         n=0; while [ -e /proc/$orphan ] && [ $n -lt 500 ]; do sleep 0.01; n=$((n + 1)); done; \
         test -e /proc/$orphan && echo left || echo reaped",
    );

    assert_eq!(told, "reaped");
}

#[test]
fn stop_reaches_the_command_through_pid_one() {
    let real = RealBox::new("");
    let mut running = real.spawn(
        &["--as", "probe"],
        "echo ready; trap 'echo stopped > said; exit 0' TERM; while :; do sleep 0.1; done",
    );

    let stop = real
        .wormhole(&["stop", "probe"])
        .output()
        .expect("stop runs");

    assert!(stop.status.success(), "{}", stderr(&stop));
    running.wait().expect("the box ends");
    let said = std::fs::read_to_string(real.workspace().join("said")).unwrap_or_default();
    assert_eq!(said, "stopped\n");
}

/// `Ctrl-C` goes to every process in the terminal's foreground group, wormhole
/// included.
#[test]
fn an_interrupt_does_not_kill_wormhole_while_the_box_runs() {
    let real = RealBox::new("");
    let mut child = real.spawn(
        &[],
        "echo ready; while [ ! -e go ]; do sleep 0.01; done; exit 7",
    );

    signal(&child, nix::sys::signal::Signal::SIGINT);
    std::fs::write(real.workspace().join("go"), "").expect("go");

    let status = child.wait().expect("wormhole should exit on its own");
    assert_eq!(status.code(), Some(7));
}

#[test]
fn the_box_dies_with_its_launcher() {
    let real = RealBox::new("");
    // A distinctive duration, so the test finds exactly its own box.
    let mut launcher = real.spawn(&[], "echo ready; sleep 47");
    let alive = || {
        let out = Command::new("pgrep")
            .args(["-f", "sleep 47"])
            .output()
            .expect("pgrep runs");
        stdout(&out)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
    };
    assert!(alive() > 0, "the box's sleep never started");

    signal(&launcher, nix::sys::signal::Signal::SIGKILL);
    let _ = launcher.wait();

    let gone = (0..100).any(|_| {
        if alive() == 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        false
    });
    assert!(gone, "the box outlived the launcher that was killed");
}

#[test]
fn the_box_is_you_at_home_on_a_host_called_wormhole() {
    let real = RealBox::new("");
    let user = nix::unistd::User::from_uid(nix::unistd::getuid())
        .expect("passwd lookup")
        .expect("passwd entry");

    let told = real.out("id -u; echo $HOME; uname -n; echo $PATH");

    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(lines[0], nix::unistd::getuid().as_raw().to_string());
    assert_eq!(lines[1], format!("/home/{}", user.name));
    assert_eq!(lines[2], "wormhole");
    // The box's own PATH: the host's names another filesystem.
    assert_eq!(
        lines[3],
        wormhole_core::mount_plan::box_path(Path::new(lines[1]))
    );
}

#[test]
fn the_root_holds_the_image_and_the_plan_and_nothing_else() {
    let real = RealBox::new("");
    let mut expected: BTreeSet<String> = [".", "..", "dev", "etc", "home", "proc", "run", "tmp"]
        .map(str::to_owned)
        .into();
    expected.extend(
        std::fs::read_dir(real.image())
            .expect("image")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("utf-8")
            }),
    );
    // The way to the workspace, which is at its host path.
    expected.extend(
        real.workspace()
            .components()
            .nth(1)
            .map(|top| top.as_os_str().to_string_lossy().into_owned()),
    );

    let listing = real.out("ls -a /");

    let seen: BTreeSet<String> = listing.split_whitespace().map(str::to_owned).collect();
    assert_eq!(seen, expected);
}

#[test]
fn etc_holds_only_the_synthetic_files() {
    let listing = RealBox::new("").out("ls -a /etc");
    let seen: BTreeSet<&str> = listing.split_whitespace().collect();
    let expected: BTreeSet<&str> = [
        ".",
        "..",
        "group",
        "hosts",
        "passwd",
        "profile.d",
        "resolv.conf",
    ]
    .into();
    assert_eq!(seen, expected);
}

#[test]
fn without_dns_the_box_asks_pasta_which_asks_the_hosts_resolver() {
    assert_eq!(
        RealBox::new("").out("cat /etc/resolv.conf"),
        "nameserver 169.254.1.1"
    );
}

#[test]
fn without_dns_a_box_on_the_hosts_network_reads_its_resolver() {
    let host = std::fs::read_to_string("/etc/resolv.conf").expect("the host has a resolver");
    let real = RealBox::new("[access]\nnetwork = \"host\"\n");
    assert_eq!(real.out("cat /etc/resolv.conf"), host.trim());
}

#[test]
fn a_named_resolver_is_the_only_one_the_box_sees() {
    let real = RealBox::new("[access]\ndns = \"1.1.1.1\"\n");
    assert_eq!(real.out("cat /etc/resolv.conf"), "nameserver 1.1.1.1");
}

#[test]
fn the_workspace_is_at_its_host_path_and_what_the_box_writes_there_is_yours() {
    use std::os::unix::fs::MetadataExt;
    let real = RealBox::new("");

    let inside = real.out("test -f wormhole.toml && echo boxed > probe && pwd");

    assert_eq!(inside, real.workspace().display().to_string());
    let probe = real.workspace().join("probe");
    assert_eq!(
        std::fs::read_to_string(&probe).expect("readable"),
        "boxed\n"
    );
    assert_eq!(
        std::fs::metadata(&probe).expect("there").uid(),
        nix::unistd::getuid().as_raw()
    );
}

#[test]
fn the_box_sees_only_its_own_processes_and_its_command_is_init_s_child() {
    let real = RealBox::new("");
    let host_pid = std::process::id();

    let told = real.out(&format!(
        "echo $$; test ! -e /proc/{host_pid} && echo hidden; ls /proc"
    ));

    let mut lines = told.lines();
    assert_eq!(lines.next(), Some("2"));
    assert_eq!(lines.next(), Some("hidden"), "host pid {host_pid} leaked");
    let pids: BTreeSet<&str> = lines
        .flat_map(str::split_whitespace)
        .filter(|entry| entry.chars().all(|c| c.is_ascii_digit()))
        .collect();
    // The init, the command, and the `ls` it forked.
    assert!(pids.len() <= 3 && pids.contains("1"), "{told}");
}

#[test]
fn dev_holds_only_the_planned_nodes_and_they_work() {
    let real = RealBox::new("");

    let listing = real.out(
        "echo x > /dev/null && head -c 4 /dev/urandom > /dev/null && \
         ls /dev/pts > /dev/null && test -c /dev/ptmx && \
         echo x | cat /dev/stdin > /dev/null && : > /dev/stdout && ls /dev/fd/ > /dev/null && \
         ls -a /dev",
    );

    let seen: BTreeSet<&str> = listing.split_whitespace().collect();
    let expected: BTreeSet<&str> = [
        ".", "..", "fd", "full", "null", "pts", "ptmx", "random", "shm", "stderr", "stdin",
        "stdout", "tty", "urandom", "zero",
    ]
    .into();
    assert_eq!(seen, expected);
}

#[test]
fn a_build_box_reads_its_own_stdin_through_dev() {
    let said = built_from(
        &Sandbox::new(),
        "build = [\"echo through-dev | cat /dev/stdin; ls /dev/fd/ > /dev/null && echo fd\"]\n",
    );

    assert!(said.contains("through-dev\n"), "{said}");
    assert!(said.contains("fd\n"), "{said}");
}

#[test]
fn the_home_is_kept_between_starts_and_tmp_is_not() {
    let real = RealBox::new("");
    real.said(&[], "touch /tmp/probe \"$HOME/probe\"");

    let told = real.out("test -e \"$HOME/probe\" && echo kept; test -e /tmp/probe || echo gone");

    assert_eq!(told, "kept\ngone");
}

#[test]
fn a_grant_is_read_only_and_a_writable_path_is_not() {
    let granted = tempfile::tempdir().expect("temp dir");
    let writable = tempfile::tempdir().expect("temp dir");
    let read = granted.path().to_str().expect("utf-8 temp path");
    let write = writable.path().to_str().expect("utf-8 temp path");
    std::fs::write(granted.path().join("in"), "granted\n").expect("write");
    let real = RealBox::new(&format!(
        "[access]\ngrants = [\"{read}\"]\nwritable = [\"{write}\"]\n"
    ));

    let seen = real.out(&format!(
        "cat {read}/in; touch {read}/out 2>/dev/null || echo refused; touch {write}/out"
    ));

    assert_eq!(seen, "granted\nrefused");
    assert!(!granted.path().join("out").exists());
    assert!(
        writable.path().join("out").exists(),
        "write did not reach host"
    );
}

#[test]
fn a_mount_inside_a_read_only_grant_is_read_only_too() {
    let real = RealBox::new("");
    let granted = real.sandbox.host_home().join("granted");
    let mounted = granted.join("mounted");
    std::fs::create_dir_all(&mounted).expect("mount point");
    let path = granted.to_str().expect("utf-8 temp path");
    real.rewrite(&format!(
        "[access]\nnetwork = \"host\"\ngrants = [\"{path}\"]\n"
    ));
    let inner = real.wormhole(&[
        "box",
        "--",
        "/bin/sh",
        "-c",
        &format!(
            "echo {MARK}; grep -c ' {path}/mounted ' /proc/self/mountinfo; \
             touch {path}/mounted/x 2>/dev/null || echo refused"
        ),
    ]);

    // Only root in a namespace of its own lets a test mount: there, a
    // writable tmpfs inside the grant, then the box as this user again.
    let mut outer = Command::new("unshare");
    outer
        .args(["--map-root-user", "--mount", "--", "sh", "-c"])
        .arg(
            "mount -t tmpfs tmpfs \"$0\" && \
             exec unshare --map-user=\"$uid\" --map-group=\"$gid\" -- \"$@\"",
        )
        .arg(&mounted)
        .env("uid", nix::unistd::getuid().to_string())
        .env("gid", nix::unistd::getgid().to_string())
        .arg(inner.get_program())
        .args(inner.get_args())
        .current_dir(inner.get_current_dir().expect("workspace"));
    for (name, value) in inner.get_envs() {
        if let Some(value) = value {
            outer.env(name, value);
        }
    }
    let output = outer.output().expect("unshare runs");

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(after_mark(&stdout(&output)), "1\nrefused");
}

/// Every bind source is a path with no link in it, so a mount can refuse
/// one that gained a link since the plan: the data directory is resolved.
#[test]
fn a_data_directory_reached_through_a_link_still_starts_a_box() {
    let real = RealBox::new("");
    let link = real.sandbox.host_home().join("data-link");
    std::os::unix::fs::symlink(real.sandbox.data(), &link).expect("link");

    let output = real
        .wormhole(&["box", "--", "/bin/true"])
        .env("XDG_DATA_HOME", &link)
        .output()
        .expect("wormhole runs");

    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn the_workspace_git_cannot_be_written_or_replaced_unless_writable() {
    let try_git = "echo '[core]' >> .git/config 2>/dev/null || echo config; \
                   mv .git gone 2>/dev/null || echo moved";
    let real = RealBox::new("");
    std::fs::create_dir(real.workspace().join(".git")).expect(".git");
    std::fs::write(real.workspace().join(".git/config"), "").expect("config");

    assert_eq!(real.out(try_git), "config\nmoved");

    real.rewrite("[access]\nwritable = [\".git\"]\n");
    assert_eq!(
        real.out("echo '[core]' >> .git/config && echo written"),
        "written"
    );
}

#[test]
fn an_ungranted_host_path_stays_invisible() {
    let hidden = tempfile::tempdir().expect("temp dir");
    let path = hidden.path().to_str().expect("utf-8 temp path");
    std::fs::write(hidden.path().join("secret"), "x").expect("write");

    let told = RealBox::new("").out(&format!("test -e {path}/secret || echo invisible"));

    assert_eq!(told, "invisible");
}

#[test]
fn a_relative_grant_is_a_read_only_path_in_the_workspace() {
    let real = RealBox::new("[access]\ngrants = [\"notes\"]\n");
    std::fs::create_dir(real.workspace().join("notes")).expect("notes");

    let told = real.out("touch notes/x 2>/dev/null || echo refused; touch y && echo free");

    assert_eq!(told, "refused\nfree");
}

#[test]
fn the_box_has_its_own_ipc_namespace() {
    let host = std::fs::read_link("/proc/self/ns/ipc").expect("the host's ipc namespace");

    let seen = RealBox::new("").out("ls -l /proc/self/ns/ipc");

    assert!(!seen.contains(host.to_str().expect("utf-8")), "{seen}");
}

#[test]
fn the_box_cannot_reach_an_abstract_socket_outside_it() {
    use std::os::linux::net::SocketAddrExt as _;
    let name = format!("wormhole-test-{}", std::process::id());
    let address = std::os::unix::net::SocketAddr::from_abstract_name(&name).expect("a name");
    let _listening = std::os::unix::net::UnixListener::bind_addr(&address).expect("listening");

    let sandbox = Sandbox::new();
    built_on(curl_tarball(), &sandbox, "");

    let told = RealBox { sandbox }.out(&format!(
        "curl -s -m 3 --abstract-unix-socket {name} http://host/; echo $?"
    ));

    // 7 is curl's "could not connect"; a connection would time out, 28.
    assert_eq!(told, "7");
}

/// What a box's curl says to a service on the host's loopback that answers
/// every request: 0 is an answer, 7 "could not connect".
fn curl_to_the_hosts_loopback(access: &str) -> String {
    use std::io::{Read as _, Write as _};
    let listening = std::net::TcpListener::bind("127.0.0.1:0").expect("listening");
    let port = listening.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        for stream in listening.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let sandbox = Sandbox::new();
    built_on(curl_tarball(), &sandbox, access);

    RealBox { sandbox }.out(&format!("curl -s -m 3 http://127.0.0.1:{port}/; echo $?"))
}

#[test]
fn the_box_cannot_reach_a_service_on_the_hosts_loopback() {
    assert_eq!(curl_to_the_hosts_loopback(""), "7");
}

#[test]
fn a_box_on_the_hosts_network_reaches_its_loopback() {
    assert_eq!(
        curl_to_the_hosts_loopback("[access]\nnetwork = \"host\"\n"),
        "0"
    );
}

#[test]
fn the_box_has_no_route_to_cloud_metadata() {
    let routes = RealBox::new("").out("cat /proc/net/route");

    // 169.254.169.254 as the kernel prints it: little-endian hex.
    let flags = routes
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|fields| fields.get(1) == Some(&"FEA9FEA9"))
        .and_then(|fields| u16::from_str_radix(fields.get(3)?, 16).ok())
        .unwrap_or_else(|| panic!("no route names it: {routes}"));
    assert_ne!(
        flags & nix::libc::RTF_REJECT,
        0,
        "the route to it leads somewhere: {routes}"
    );
}

#[test]
fn a_file_the_caller_left_open_does_not_reach_the_box() {
    use std::os::fd::AsRawFd as _;
    let real = RealBox::new("");
    let null = std::fs::File::open("/dev/null").expect("/dev/null");
    let inherited = nix::unistd::dup(&null).expect("a copy without close-on-exec");

    let fd = inherited.as_raw_fd();
    let seen = real.out(&format!(
        "test -e /proc/self/fd/{fd} && echo leaked || echo closed"
    ));

    assert_eq!(seen, "closed");
}

#[test]
fn the_build_box_is_narrowed_too() {
    let sandbox = Sandbox::new();

    let said = built_from(
        &sandbox,
        "build = [\"unshare -Ur true 2>/dev/null || echo no namespace; \
         grep NoNewPrivs /proc/self/status\"]\n",
    );

    assert!(said.contains("no namespace"), "{said}");
    assert!(said.contains("NoNewPrivs:\t1"), "{said}");
}

/// A nested user namespace starts with every capability again.
#[test]
fn a_box_holds_no_capability_and_cannot_regain_one() {
    let told = RealBox::new("").out(
        "grep -E 'CapBnd|NoNewPrivs' /proc/self/status; \
         unshare -Ur true 2>/dev/null && echo nested || echo refused",
    );
    assert!(
        told.contains("CapBnd:\t0000000000000000"),
        "the box holds a capability: {told}"
    );
    assert!(
        told.contains("NoNewPrivs:\t1"),
        "the box may gain privileges: {told}"
    );
    assert!(
        told.ends_with("refused"),
        "the box opened a nested user namespace: {told}"
    );
}

#[test]
fn an_attached_session_joins_the_box_and_is_narrowed_like_it() {
    let real = RealBox::new("");
    let mut running = real.spawn(&["--as", "probe"], "echo ready; sleep 300");

    let joined = real.attached("probe", "uname -n; echo $$");
    let narrowed = real.attach("probe", "grep -E 'CapBnd|NoNewPrivs' /proc/self/status");
    let nested = real.attach("probe", "unshare -Ur true");
    let env = real
        .wormhole(&[
            "attach",
            "probe",
            "--",
            "sh",
            "-c",
            "echo \"[$HOST_ONLY] $HOME\"",
        ])
        .env("HOST_ONLY", "secret")
        .output()
        .expect("attach should run");
    let _ = running.kill();
    let _ = running.wait();

    let mut lines = joined.lines();
    assert_eq!(
        lines.next(),
        Some("wormhole"),
        "the session is not in the box: {joined}"
    );
    // A pid in the box's own namespace: small, where a host pid would not be.
    let pid = lines.next().and_then(|pid| pid.parse::<u32>().ok());
    assert!(
        pid.is_some_and(|pid| pid < 100),
        "the session is not among the box's processes: {joined}"
    );
    let narrowed = stdout(&narrowed);
    assert!(
        narrowed.contains("CapBnd:\t0000000000000000"),
        "an attached session kept capabilities: {narrowed}"
    );
    assert!(
        narrowed.contains("NoNewPrivs:\t1"),
        "an attached session may gain privileges: {narrowed}"
    );
    assert!(
        !nested.status.success(),
        "an attached session opened a nested user namespace"
    );
    let env = stdout(&env);
    assert!(
        env.starts_with("[] /home/"),
        "the host's environment reached the session: {env}"
    );
}

/// Builds the sandbox's image from a recipe body appended after `[image]`,
/// and returns what the build said.
fn built_from(sandbox: &Sandbox, image_body: &str) -> String {
    built_on(image_tarball(), sandbox, image_body)
}

fn built_on((tarball, digest): &(String, String), sandbox: &Sandbox, image_body: &str) -> String {
    write_manifest(
        sandbox.workspace(),
        &Base::file(tarball, digest),
        image_body,
    );

    let built = sandbox.build();
    let stdout = stdout(&built);
    let stderr = stderr(&built);
    assert!(built.status.success(), "{stdout}\n{stderr}");
    stdout
}

#[test]
fn a_build_box_reads_the_artifact_the_host_proved() {
    let sandbox = Sandbox::new();
    let data_home = sandbox.data().to_owned();
    let artifact = sandbox.path().join("tool");
    std::fs::write(&artifact, "the real bytes\n").expect("artifact written");

    let digest = wormhole_core::sha256_hex(b"the real bytes\n");
    let stdout = built_from(
        &sandbox,
        &format!(
            "build = [\"read line < /tmp/tool; echo \\\"the box read: $line\\\"\"]\n\
             [[image.artifact]]\nurl = \"file://{}\"\nsha256 = \"{digest}\"\ninto = \"/tmp/tool\"\n",
            artifact.display()
        ),
    );
    assert!(stdout.contains("the box read: the real bytes"), "{stdout}");

    // `/tmp` in a build is a scratch tmpfs: the artifact is not in the image.
    let image = one_image(&data_home);
    assert!(
        !image.join("tmp/tool").exists(),
        "{image:?} kept the artifact"
    );

    let cached = data_home.join("wormhole/artifacts").join(&digest);
    let mode = std::fs::metadata(&cached)
        .expect("cached")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o444, "{cached:?} is {:o}", mode & 0o777);
}

#[test]
fn the_build_box_is_pointed_at_the_host_bundle_it_was_given() {
    let sandbox = Sandbox::new();
    let data_home = sandbox.data().to_owned();
    let bundle = wormhole_core::ca::CA_BUNDLE_IN_BUILD;
    let stdout = built_from(
        &sandbox,
        &format!(
            "build = [\"echo \\\"points at $SSL_CERT_FILE\\\"; \
             read first < {bundle}; echo \\\"holds $first\\\"\"]\n\
             [access]\nhost_ca = true\n"
        ),
    );
    assert!(stdout.contains(&format!("points at {bundle}")), "{stdout}");

    // The host's own bundle, not just a file at that path: first lines match.
    let named = stdout
        .lines()
        .find_map(|line| line.strip_prefix("the build trusts host CA bundle "))
        .expect("the build says which bundle it trusted");
    let first = std::fs::read_to_string(named)
        .expect("the host bundle is readable")
        .lines()
        .next()
        .expect("it is not empty")
        .to_owned();
    assert!(stdout.contains(&format!("holds {first}")), "{stdout}");

    assert!(
        !one_image(&data_home)
            .join(bundle.trim_start_matches('/'))
            .exists(),
        "the image kept the host's bundle"
    );
}

const WRITES_THE_ROOT: &str = "( : > /bin/mark ) 2>/dev/null && echo written || echo held";

#[test]
fn a_box_runs_in_a_throwaway_copy_of_its_image() {
    let real = RealBox::new("");

    let said = real.said(&[], WRITES_THE_ROOT);

    assert!(said.contains("written"), "{said}");
    assert!(!real.image().join("bin/mark").exists());
}

#[test]
fn a_read_only_root_cannot_be_written_and_etc_still_can() {
    let real = RealBox::new("[runtime]\nrootfs = \"readonly\"\n");

    let said = real.said(
        &[],
        &format!("{WRITES_THE_ROOT}; : > /etc/note && echo etc-writable"),
    );

    assert!(said.contains("held"), "{said}");
    assert!(said.contains("etc-writable"), "{said}");
    assert!(!real.image().join("etc/note").exists());
}

#[test]
fn a_link_in_the_image_does_not_lead_a_start_onto_the_host() {
    let real = RealBox::new("");
    let victim = real.sandbox.path().join("victim");
    std::fs::write(&victim, "mine\n").expect("victim");
    let etc = real.image().join("etc");
    std::fs::create_dir_all(&etc).expect("etc");
    for name in ["hosts", "passwd", "resolv.conf"] {
        std::os::unix::fs::symlink(&victim, etc.join(name)).expect("planted");
    }

    for runtime in ["", "[runtime]\nrootfs = \"readonly\"\n"] {
        real.rewrite(runtime);

        let said = real.said(&[], "read line < /etc/hosts; echo \"hosts: $line\"");

        assert!(
            said.contains("hosts: 127.0.0.1 localhost"),
            "{runtime:?} {said}"
        );
        assert_eq!(
            std::fs::read_to_string(&victim).expect("there"),
            "mine\n",
            "{runtime:?}"
        );
    }
}

#[test]
fn a_shared_login_is_the_host_file_in_the_box() {
    let real = RealBox::new("[agent]\nrun = \"claude\"\n");
    let login = real.sandbox.host_home().join(".claude/.credentials.json");
    std::fs::write(&login, "host-login\n").expect("host login");

    let said = real.said(
        &["--credentials", "share"],
        "read line < ~/.claude/.credentials.json; echo \"box read: $line\"; \
         echo refreshed > ~/.claude/.credentials.json",
    );

    assert!(said.contains("box read: host-login"), "{said}");
    assert_eq!(
        std::fs::read_to_string(&login).expect("there"),
        "refreshed\n"
    );
}

#[test]
fn a_lent_key_signs_through_the_agent_and_never_enters_the_box() {
    let sandbox = Sandbox::new();
    let ssh = sandbox.host_home().join(".ssh");
    std::fs::create_dir_all(&ssh).expect("host .ssh");
    for name in ["id", "github"] {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
            .arg(ssh.join(name))
            .status()
            .expect("ssh-keygen runs");
        assert!(made.success());
    }
    let host_key = std::fs::read_to_string(ssh.join("github.pub")).expect("host key");
    std::fs::write(ssh.join("known_hosts"), format!("github.com {host_key}")).expect("known");
    built_on(
        ssh_add_tarball(),
        &sandbox,
        "[access.ssh]\nkey = \"~/.ssh/id\"\nhosts = [\"github.com\"]\n",
    );

    let told = RealBox { sandbox }.out(
        "ssh-add -l | grep -c ' id (ED25519)$'; \
         grep -c '^github.com ssh-ed25519 ' /etc/ssh/ssh_known_hosts; \
         ls ~/.ssh 2>/dev/null | grep -c . ; true",
    );

    assert_eq!(told.split_whitespace().collect::<Vec<_>>(), ["1", "1", "0"]);
}

#[test]
fn a_box_holds_no_environment_but_the_declared() {
    let real = RealBox::new("");

    let output = real
        .wormhole(&["box", "--", "/bin/sh", "-c", "echo \"leak=[$HOST_ONLY]\""])
        .env("HOST_ONLY", "secret")
        .output()
        .expect("wormhole should spawn");

    let said = stdout(&output);
    assert!(said.contains("leak=[]"), "{said}");
}

/// A stand-in for `systemd-run --scope`: records what it was asked for,
/// then becomes the command, as the real one does.
fn fake_scope_maker(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let script = bin.join("systemd-run");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$@\" > {}\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
            dir.join("asked").display()
        ),
    )
    .expect("script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
    bin
}

#[test]
fn a_limited_box_starts_inside_a_scope_carrying_its_limits() {
    let real = RealBox::new("[limits]\nmemory = \"64M\"\npids = 20\ncpu = \"1.5\"\n");
    let bin = fake_scope_maker(real.sandbox.path());
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").expect("a PATH")
    );

    let output = real
        .wormhole(&["box", "--", "/bin/sh", "-c", "echo inside"])
        .env("PATH", path)
        .output()
        .expect("wormhole should spawn");

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("inside"));
    let asked = std::fs::read_to_string(real.sandbox.path().join("asked")).expect("it was asked");
    assert!(
        asked.starts_with(
            "--user --scope --quiet --collect \
             --property CPUQuota=150% --property MemoryMax=67108864 --property TasksMax=20 -- "
        ),
        "{asked}"
    );
    assert!(asked.contains("__boxed"), "{asked}");
}
