//! Integration tests that need a real kernel with unprivileged user
//! namespaces. Run on the host: `cargo test -p wormhole --features kernel-tests`
//!
//! Every box here is a real `wormhole box`, started from an image built
//! out of the host's own tools.
#![cfg(feature = "kernel-tests")]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

mod common;
use common::{build_in, one_image, rootfs_with};

/// What the test image holds, under `/bin`.
const TOOLS: &[&str] = &[
    "sh", "true", "false", "sleep", "id", "ls", "cat", "touch", "head", "uname", "unshare", "grep",
];

/// Printed by a box's script before its own output, so a test reads what
/// the command said and not what `wormhole box` said first.
const MARK: &str = "--box--";

/// A workspace, its built image and the host around them.
struct RealBox {
    temp: tempfile::TempDir,
    data: PathBuf,
}

impl RealBox {
    /// `manifest` is appended after `[image]`: more image keys, or tables
    /// of its own.
    fn new(manifest: &str) -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let (_, data) = built_from(temp.path(), manifest);
        std::fs::create_dir_all(temp.path().join("host/.claude")).expect("host home");
        RealBox { temp, data }
    }

    fn workspace(&self) -> PathBuf {
        self.temp.path().join("workspace")
    }

    fn wormhole(&self, args: &[&str]) -> Command {
        let mut command = common::binary();
        command
            .args(args)
            .current_dir(self.workspace())
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", self.temp.path().join("config"))
            .env("HOME", self.temp.path().join("host"));
        command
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
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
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
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        after_mark(&String::from_utf8_lossy(&output.stdout))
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

fn signal(child: &Child, signal: nix::sys::signal::Signal) {
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).expect("pid fits"));
    nix::sys::signal::kill(pid, signal).expect("the signal should be deliverable");
}

#[test]
fn the_commands_exit_code_is_wormholes() {
    let real = RealBox::new("");
    assert_eq!(real.code(&["/bin/true"]), Some(0));
    assert_eq!(real.code(&["/bin/false"]), Some(1));
    assert_eq!(real.code(&["sh", "-c", "exit 7"]), Some(7));
}

#[test]
fn a_command_that_is_not_there_exits_127() {
    assert_eq!(RealBox::new("").code(&["/no/such/binary"]), Some(127));
    assert_eq!(RealBox::new("").code(&["no-such-binary"]), Some(127));
}

/// PID 1 with no handler for a signal ignores it when it comes from
/// inside its own namespace: the kernel rule that makes `kill -9 1` do
/// nothing in a container.
#[test]
fn pid_one_survives_a_sigkill_from_inside_the_box() {
    assert_eq!(RealBox::new("").out("kill -9 $$; echo alive"), "alive");
}

/// `Ctrl-C` goes to every process in the terminal's foreground group.
/// Only the box may react to it: if `wormhole` died there, the shell would
/// take the prompt back while the box still held the terminal.
#[test]
fn an_interrupt_does_not_kill_wormhole_while_the_box_runs() {
    let real = RealBox::new("");
    let mut child = real.spawn(&[], "echo ready; sleep 1; exit 7");

    signal(&child, nix::sys::signal::Signal::SIGINT);

    let status = child.wait().expect("wormhole should exit on its own");
    assert_eq!(status.code(), Some(7));
}

/// A killed launcher must not leave the agent running detached over the
/// live workspace: the claim dies with the launcher, and a second box
/// would open the same home behind it.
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
        String::from_utf8_lossy(&out.stdout)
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
        std::fs::read_dir(one_image(&real.data))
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
fn without_dns_the_box_reads_the_hosts_resolver() {
    let host = std::fs::read_to_string("/etc/resolv.conf").expect("the host has a resolver");
    assert_eq!(RealBox::new("").out("cat /etc/resolv.conf"), host.trim());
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
fn the_box_sees_only_its_own_processes_and_its_command_is_pid_one() {
    let real = RealBox::new("");
    let host_pid = std::process::id();

    let told = real.out(&format!(
        "echo $$; test ! -e /proc/{host_pid} && echo hidden; ls /proc"
    ));

    let mut lines = told.lines();
    assert_eq!(lines.next(), Some("1"));
    assert_eq!(lines.next(), Some("hidden"), "host pid {host_pid} leaked");
    let pids: BTreeSet<&str> = lines
        .flat_map(str::split_whitespace)
        .filter(|entry| entry.chars().all(|c| c.is_ascii_digit()))
        .collect();
    // PID 1 and the `ls` it forked.
    assert!(pids.len() <= 2 && pids.contains("1"), "{told}");
}

#[test]
fn dev_holds_only_the_planned_nodes_and_they_work() {
    let real = RealBox::new("");

    let listing = real.out(
        "echo x > /dev/null && head -c 4 /dev/urandom > /dev/null && \
         ls /dev/pts > /dev/null && test -c /dev/ptmx && ls -a /dev",
    );

    let seen: BTreeSet<&str> = listing.split_whitespace().collect();
    let expected: BTreeSet<&str> = [
        ".", "..", "full", "null", "pts", "ptmx", "random", "shm", "tty", "urandom", "zero",
    ]
    .into();
    assert_eq!(seen, expected);
}

#[test]
fn the_home_is_kept_between_starts_and_tmp_is_not() {
    let real = RealBox::new("");
    real.said(&[], "touch /tmp/probe \"$HOME/probe\"");

    let told = real.out("test -e \"$HOME/probe\" && echo kept; test -e /tmp/probe || echo gone");

    assert_eq!(told, "kept\ngone");
}

#[test]
fn a_granted_path_is_readable_and_writable_in_the_box() {
    let granted = tempfile::tempdir().expect("temp dir");
    let path = granted.path().to_str().expect("utf-8 temp path");
    std::fs::write(granted.path().join("in"), "granted\n").expect("write");
    let real = RealBox::new(&format!("[access]\ngrants = [\"{path}\"]\n"));

    let seen = real.out(&format!("cat {path}/in && touch {path}/out"));

    assert_eq!(seen, "granted");
    assert!(
        granted.path().join("out").exists(),
        "write did not reach host"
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
fn a_relative_grant_is_refused() {
    let real = RealBox::new("[access]\ngrants = [\"relative/path\"]\n");

    let output = real.exec(&[], &["/bin/true"]);

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("grant must be an absolute path"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A nested user namespace starts with every capability again, so an
/// agent that could make one would undo the empty set the box dropped to.
#[test]
fn a_box_cannot_open_a_nested_user_namespace() {
    let output = RealBox::new("").exec(&[], &["unshare", "-Ur", "true"]);
    assert!(
        !output.status.success(),
        "the box opened a nested user namespace: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_box_can_still_fork_and_run_ordinary_programs() {
    let seen = RealBox::new("").out("for i in 1 2 3; do echo line $i; done");
    assert_eq!(seen, "line 1\nline 2\nline 3");
}

#[test]
fn a_box_holds_no_capability_and_cannot_regain_one() {
    let told = RealBox::new("").out("grep -E 'CapBnd|NoNewPrivs' /proc/self/status");
    assert!(told.contains("CapBnd:\t0000000000000000"), "{told}");
    assert!(told.contains("NoNewPrivs:\t1"), "{told}");
}

#[test]
fn attach_joins_a_running_box() {
    let real = RealBox::new("");
    let mut running = real.spawn(&["--as", "probe"], "echo ready; sleep 5");

    let told = real.attached("probe", "uname -n; echo $$");

    let mut lines = told.lines();
    assert_eq!(lines.next(), Some("wormhole"));
    // Inside the box's pid namespace, where the host's pids mean nothing.
    assert!(
        lines
            .next()
            .expect("a pid")
            .parse::<u32>()
            .expect("a number")
            < 100
    );
    running.wait().expect("box should exit");
}

/// A session is the ordinary way back into a box, so it gets what the
/// first one got: no capability, no-new-privs, the seccomp filter, and
/// the box's own environment.
#[test]
fn an_attached_session_is_narrowed_like_the_box_itself() {
    let real = RealBox::new("");
    let mut running = real.spawn(&["--as", "probe"], "echo ready; sleep 5");

    let status = real.attach("probe", "grep -E 'CapBnd|NoNewPrivs' /proc/self/status");
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(
        text.contains("CapBnd:\t0000000000000000"),
        "an attached session kept capabilities: {text}"
    );
    assert!(text.contains("NoNewPrivs:\t1"), "{text}");

    let nested = real.attach("probe", "unshare -Ur true");
    assert!(
        !nested.status.success(),
        "an attached session opened a nested user namespace"
    );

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
    let told = String::from_utf8_lossy(&env.stdout);
    assert!(told.starts_with("[] /home/"), "{told}");

    running.wait().expect("box should exit");
}

/// Builds an image from a recipe body and returns what the build said and
/// the data home it built into. The tests below differ only in that body
/// and in what they assert about it.
fn built_from(temp: &std::path::Path, image_body: &str) -> (String, std::path::PathBuf) {
    let (url, digest) = image_tarball();
    let workspace = temp.join("workspace");
    let data_home = temp.join("data");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let version = wormhole_core::manifest::VERSION;
    std::fs::write(
        workspace.join("wormhole.toml"),
        format!(
            "version = {version}\n[image]\nbase = \"file://{url}\"\n\
             base_sha256 = \"{digest}\"\n{image_body}"
        ),
    )
    .expect("manifest written");

    let built = build_in(&workspace, &data_home);
    let stdout = String::from_utf8_lossy(&built.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{stdout}\n{stderr}");
    (stdout, data_home)
}

/// The whole point of an artifact, end to end: the host fetches it, proves
/// its digest, and the build box reads the bytes without opening a single
/// connection of its own. A network that intercepts TLS has nothing to
/// intercept.
#[test]
fn a_build_box_reads_the_artifact_the_host_proved() {
    let temp = tempfile::tempdir().expect("temp dir");
    let artifact = temp.path().join("tool");
    std::fs::write(&artifact, "the real bytes\n").expect("artifact written");

    let digest = wormhole_core::sha256_hex(b"the real bytes\n");
    let (stdout, data_home) = built_from(
        temp.path(),
        &format!(
            "build = [\"read line < /tmp/tool; echo \\\"the box read: $line\\\"\"]\n\
             [[image.artifact]]\nurl = \"file://{}\"\nsha256 = \"{digest}\"\ninto = \"/tmp/tool\"\n",
            artifact.display()
        ),
    );
    assert!(stdout.contains("the box read: the real bytes"), "{stdout}");

    // The artifact served the build and is not in the image: it lived on
    // the scratch tmpfs, which the finished image never carried.
    let image = one_image(&data_home);
    assert!(
        !image.join("tmp/tool").exists(),
        "{image:?} kept the artifact"
    );

    // Sealed read-only and not executable where its identity is
    // established, so "an artifact is not something a build runs by
    // accident" is a fact about the cache rather than about curl's umask.
    let cached = data_home.join("wormhole/artifacts").join(&digest);
    let mode = std::fs::metadata(&cached)
        .expect("cached")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o444, "{cached:?} is {:o}", mode & 0o777);
}

/// What the build box could not have before: the host's trust.
///
/// A recipe cannot pin what `npm` or `apk` resolve for themselves, so a
/// build still terminates some TLS of its own. On a network that
/// intercepts it — Cloudflare WARP, a corporate proxy — the image's own
/// roots refuse the interceptor's certificate and the build dies naming no
/// cause. `host_ca` now reaches the build, at a path that is neither the
/// one `apk` writes nor one an artifact could be asked for.
#[test]
fn the_build_box_is_pointed_at_the_host_bundle_it_was_given() {
    let temp = tempfile::tempdir().expect("temp dir");
    let bundle = wormhole_core::ca::CA_BUNDLE_IN_BUILD;
    let (stdout, data_home) = built_from(
        temp.path(),
        &format!(
            "build = [\"echo \\\"points at $SSL_CERT_FILE\\\"; \
             read first < {bundle}; echo \\\"holds $first\\\"\"]\n\
             [access]\nhost_ca = true\n"
        ),
    );
    assert!(stdout.contains(&format!("points at {bundle}")), "{stdout}");

    // Not merely a file at that path: the host's own, proved by reading
    // the same first line the build box read.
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
    assert!(!one_image(&real.data).join("bin/mark").exists());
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
    assert!(!one_image(&real.data).join("etc/note").exists());
}

#[test]
fn a_link_in_the_image_does_not_lead_a_start_onto_the_host() {
    for runtime in ["", "[runtime]\nrootfs = \"readonly\"\n"] {
        let real = RealBox::new(runtime);
        let victim = real.temp.path().join("victim");
        std::fs::write(&victim, "mine\n").expect("victim");
        let etc = one_image(&real.data).join("etc");
        std::fs::create_dir_all(&etc).expect("etc");
        for name in ["hosts", "passwd", "resolv.conf"] {
            std::os::unix::fs::symlink(&victim, etc.join(name)).expect("planted");
        }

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
    let login = real.temp.path().join("host/.claude/.credentials.json");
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
fn a_box_holds_no_environment_but_the_declared() {
    let real = RealBox::new("");

    let output = real
        .wormhole(&["box", "--", "/bin/sh", "-c", "echo \"leak=[$HOST_ONLY]\""])
        .env("HOST_ONLY", "secret")
        .output()
        .expect("wormhole should spawn");

    let said = String::from_utf8_lossy(&output.stdout);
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
    let bin = fake_scope_maker(real.temp.path());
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

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("inside"));
    let asked = std::fs::read_to_string(real.temp.path().join("asked")).expect("it was asked");
    assert!(
        asked.starts_with(
            "--user --scope --quiet --collect \
             --property CPUQuota=150% --property MemoryMax=67108864 --property TasksMax=20 -- "
        ),
        "{asked}"
    );
    assert!(asked.contains("__boxed"), "{asked}");
}
