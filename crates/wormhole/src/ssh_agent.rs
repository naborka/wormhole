//! The box's own ssh-agent, on the host. What it may do is decided in
//! [`wormhole_core::ssh`]; this module only runs it.

use std::io::BufRead as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use wormhole_core::{manifest, spec, ssh};

const SOCKET: &str = "ssh-agent.sock";
const KNOWN_HOSTS: &str = "ssh_known_hosts";

/// Lives as long as the start: the process holds the agent's stdout open,
/// and the agent dies with the launcher.
pub(crate) struct Agent {
    _process: Child,
    pub(crate) lent: spec::SshAgent,
}

/// `known` is the host's `known_hosts`; only the lines for `ssh.hosts`
/// reach the box and the constraint.
pub(crate) fn start(lent: &manifest::Ssh, known: &Path, dir: &Path) -> Result<Agent, String> {
    let key = crate::seed::expand_home(&lent.key)?;
    let known_hosts = dir.join(KNOWN_HOSTS);
    std::fs::write(&known_hosts, known_lines(&lent.hosts, known)?)
        .map_err(|e| format!("cannot write {}: {e}", known_hosts.display()))?;
    let socket = dir.join(SOCKET);
    let mut process = spawn(&socket)?;
    if let Err(e) = add(&key, &lent.hosts, &known_hosts, &socket) {
        let _ = process.kill();
        let _ = process.wait();
        return Err(e);
    }
    Ok(Agent {
        _process: process,
        lent: spec::SshAgent {
            socket,
            known_hosts,
            hosts: lent.hosts.clone(),
        },
    })
}

fn known_lines(hosts: &[String], known: &Path) -> Result<String, String> {
    let mut text = String::new();
    for host in hosts {
        let found = Command::new("ssh-keygen")
            .arg("-F")
            .arg(host)
            .arg("-f")
            .arg(known)
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run ssh-keygen: {e}"))?;
        let found = String::from_utf8_lossy(&found.stdout);
        let before = text.len();
        for line in ssh::known_host_lines(&found) {
            text.push_str(line);
            text.push('\n');
        }
        if text.len() == before {
            return Err(format!(
                "{host} is not in {}, so the box's agent could not tell it from any \
                 other server; connect to it once from this machine, like `ssh -T git@{host}`",
                known.display()
            ));
        }
    }
    Ok(text)
}

fn spawn(socket: &Path) -> Result<Child, String> {
    let mut agent = Command::new("ssh-agent");
    agent
        .args(ssh::agent_args(utf8(socket)?))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::boundary::die_with_launcher(&mut agent);
    let mut process = agent
        .spawn()
        .map_err(|e| format!("cannot run ssh-agent: {e}"))?;
    // It names its socket once it listens there.
    let mut said = String::new();
    let out = process.stdout.as_mut().expect("stdout is piped above");
    let read = std::io::BufReader::new(out).read_line(&mut said);
    if read.is_ok_and(|bytes| bytes > 0) {
        Ok(process)
    } else {
        let _ = process.wait();
        Err(format!(
            "ssh-agent stopped before it listened on {}",
            socket.display()
        ))
    }
}

fn add(key: &str, hosts: &[String], known_hosts: &Path, socket: &Path) -> Result<(), String> {
    let added = Command::new("ssh-add")
        .args(ssh::add_args(key, hosts, utf8(known_hosts)?))
        .env(ssh::AUTH_SOCK, socket)
        .status()
        .map_err(|e| format!("cannot run ssh-add: {e}"))?;
    if added.success() {
        Ok(())
    } else {
        Err(format!("cannot lend {key} to the box: ssh-add failed"))
    }
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn keygen(dir: &Path, name: &str) -> PathBuf {
        let key = dir.join(name);
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status()
            .expect("ssh-keygen runs");
        assert!(made.success());
        key
    }

    fn pub_line(key: &Path) -> String {
        std::fs::read_to_string(key.with_extension("pub")).expect("public key")
    }

    /// A key, and a host file knowing github.com by a host key of its own.
    fn setup() -> (tempfile::TempDir, manifest::Ssh, PathBuf) {
        let dir = tempfile::tempdir().expect("temp dir");
        let key = keygen(dir.path(), "id");
        let host_key = keygen(dir.path(), "host");
        let known = dir.path().join("known_hosts");
        std::fs::write(&known, format!("github.com {}", pub_line(&host_key))).expect("write");
        let lent = manifest::Ssh {
            key: key.display().to_string(),
            hosts: vec!["github.com".to_owned()],
        };
        (dir, lent, known)
    }

    #[test]
    fn the_agent_holds_the_key_and_signs_only_where_the_role_said() {
        let (dir, lent, known) = setup();
        let agent = start(&lent, &known, dir.path()).expect("started");

        let listed = Command::new("ssh-add")
            .arg("-L")
            .env(ssh::AUTH_SOCK, &agent.lent.socket)
            .output()
            .expect("ssh-add runs");
        let public = pub_line(Path::new(&lent.key));
        let public = public.split(' ').nth(1).expect("key field");
        assert!(String::from_utf8_lossy(&listed.stdout).contains(public));

        // Signing on a connection bound to no server is what reaching
        // anywhere else looks like to the agent: refused.
        let message = dir.path().join("message");
        std::fs::write(&message, "hi").expect("write");
        let signed = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-n", "file", "-f"])
            .arg(Path::new(&lent.key).with_extension("pub"))
            .arg(&message)
            .env(ssh::AUTH_SOCK, &agent.lent.socket)
            .stderr(Stdio::null())
            .status()
            .expect("ssh-keygen runs");
        assert!(!signed.success(), "the agent signed for no named host");

        let known_in_box = std::fs::read_to_string(&agent.lent.known_hosts).expect("read");
        assert!(known_in_box.starts_with("github.com ssh-ed25519 "));
        assert_eq!(agent.lent.hosts, lent.hosts);
    }

    #[test]
    fn a_host_this_machine_does_not_know_stops_the_start() {
        let (dir, mut lent, known) = setup();
        lent.hosts.push("gitlab.example.com".to_owned());
        let refused = start(&lent, &known, dir.path()).err().expect("refused");
        assert!(refused.contains("gitlab.example.com"), "{refused}");
        assert!(
            !dir.path().join(SOCKET).exists(),
            "no agent for a refused start"
        );
    }

    #[test]
    fn a_key_that_cannot_be_read_stops_the_start() {
        let (dir, mut lent, known) = setup();
        lent.key = dir.path().join("missing").display().to_string();
        let refused = start(&lent, &known, dir.path()).err().expect("refused");
        assert!(refused.contains("missing"), "{refused}");
    }
}
