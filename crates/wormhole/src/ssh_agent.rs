//! Host-side SSH discovery, interactive host-key trust, and the box's own
//! destination-constrained `ssh-agent`. Pure decisions live in
//! [`wormhole_core::ssh`]; this module performs host I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use wormhole_core::{boxenv, paths, spec, ssh};

use crate::{config_home, panel, replace_file, replace_file_private, seed};

const SOCKET: &str = "agent.sock";
const KNOWN_HOSTS: &str = "known_hosts";
const CONFIG: &str = "config";
const KEYS_DIR: &str = "keys";
const MAX_INCLUDE_DEPTH: usize = 4;

/// Lives as long as the box: the process holds the agent's stdout open,
/// and the agent dies with the launcher.
pub(crate) struct Agent {
    process: Option<Child>,
    pub(crate) lent: spec::SshAgent,
}

impl Agent {
    /// Ensures the box's `ssh-agent` is running on `box_dir/ssh/agent.sock`.
    pub(crate) fn ensure_running(&mut self) -> Result<(), String> {
        if let Some(child) = self.process.as_mut()
            && child.try_wait().ok().flatten().is_none()
        {
            return Ok(());
        }
        let socket = self.lent.dir.join(SOCKET);
        let child = spawn_agent(&socket)?;
        self.process = Some(child);
        Ok(())
    }

    /// Stops the box's `ssh-agent` and removes its socket.
    pub(crate) fn stop(&mut self) {
        if let Some(mut child) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(self.lent.dir.join(SOCKET));
    }
}

/// Resolved host entry shown in the TUI and `wormhole ssh list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostInfo {
    pub(crate) alias: String,
    pub(crate) target: ssh::HostTarget,
    pub(crate) user: Option<String>,
    pub(crate) key: Option<PathBuf>,
    pub(crate) trusted: bool,
    pub(crate) proxy: Option<String>,
    pub(crate) is_default: bool,
    pub(crate) is_custom: bool,
    pub(crate) known_hosts_files: Vec<PathBuf>,
}

/// Host keys fetched by `ssh-keyscan` with their SHA-256 fingerprints.
#[derive(Debug, Clone)]
pub(crate) struct ScannedKeys {
    pub(crate) target: ssh::HostTarget,
    pub(crate) raw_lines: String,
    pub(crate) fingerprints: String,
}

pub(crate) fn try_read_store() -> Result<ssh::SshStore, String> {
    let file = paths::ssh_file(&config_home());
    match std::fs::read_to_string(&file) {
        Ok(text) => ssh::parse_store(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ssh::SshStore::default()),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

pub(crate) fn try_write_store(store: &ssh::SshStore) -> Result<(), String> {
    let text = ssh::store_to_toml(store)?;
    replace_file_private(&paths::ssh_file(&config_home()), text)
}

pub(crate) fn toggle_default(alias: &str) -> Result<bool, String> {
    let mut store = try_read_store()?;
    let now_default = if let Some(pos) = store.defaults.iter().position(|h| h == alias) {
        store.defaults.remove(pos);
        false
    } else {
        store.defaults.push(alias.to_owned());
        true
    };
    try_write_store(&store)?;
    Ok(now_default)
}

pub(crate) fn add_custom(spec: &str) -> Result<String, String> {
    let (alias, host) = ssh::parse_custom_spec(spec)?;
    let mut store = try_read_store()?;
    store.custom.insert(alias.clone(), host);
    try_write_store(&store)?;
    Ok(alias)
}

pub(crate) fn remove_custom(alias: &str) -> Result<(), String> {
    let mut store = try_read_store()?;
    let removed_custom = store.custom.remove(alias).is_some();
    let had_default = store.defaults.iter().any(|h| h == alias);
    store.defaults.retain(|h| h != alias);
    if !removed_custom && !had_default {
        return Err(format!("{alias} is not a custom SSH host"));
    }
    try_write_store(&store)
}

/// Discovers hosts from `~/.ssh/config` (including `Include`s) and `~/.config/wormhole/ssh.toml`.
pub(crate) fn discover_hosts() -> Result<Vec<HostInfo>, String> {
    let store = try_read_store()?;
    let mut aliases = Vec::new();
    let mut seen = BTreeSet::new();

    if let Ok(ssh_dir) = seed::expand_home("~/.ssh") {
        let ssh_dir = PathBuf::from(ssh_dir);
        let config_path = ssh_dir.join("config");
        let mut visited = BTreeSet::new();
        collect_config_aliases(
            &config_path,
            &ssh_dir,
            0,
            &mut visited,
            &mut aliases,
            &mut seen,
        );
    }

    for alias in store.custom.keys().chain(store.defaults.iter()) {
        if seen.insert(alias.clone()) {
            aliases.push(alias.clone());
        }
    }

    let mut infos = Vec::with_capacity(aliases.len());
    for alias in &aliases {
        if let Ok(info) = resolve_host(alias, &store, None) {
            infos.push(info);
        }
    }
    Ok(infos)
}

fn collect_config_aliases(
    path: &Path,
    ssh_dir: &Path,
    depth: usize,
    visited: &mut BTreeSet<PathBuf>,
    aliases: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
) {
    if depth > MAX_INCLUDE_DEPTH {
        return;
    }
    let Ok(canonical) = std::fs::canonicalize(path) else {
        return;
    };
    if !visited.insert(canonical) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let scanned = ssh::scan_config_hosts(&text);
    for alias in scanned.aliases {
        if seen.insert(alias.clone()) {
            aliases.push(alias);
        }
    }
    for pattern in scanned.includes {
        for included in expand_include(&pattern, ssh_dir) {
            collect_config_aliases(&included, ssh_dir, depth + 1, visited, aliases, seen);
        }
    }
}

/// Expands an OpenSSH `Include` pattern (absolute, `~/...`, or relative to `~/.ssh`).
/// Supports a single `*` wildcard in the file name.
fn expand_include(pattern: &str, ssh_dir: &Path) -> Vec<PathBuf> {
    let expanded = if pattern.starts_with("~/") || pattern == "~" {
        match seed::expand_home(pattern) {
            Ok(p) => PathBuf::from(p),
            Err(_) => return Vec::new(),
        }
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let Some(name) = expanded.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    if !name.contains('*') {
        return expanded.is_file().then_some(expanded).into_iter().collect();
    }
    let Some(parent) = expanded.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut matched: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| glob_match(name, n))
        })
        .collect();
    matched.sort();
    matched
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    if let Some(first) = parts.first() {
        let Some(after) = rest.strip_prefix(first) else {
            return false;
        };
        rest = after;
    }
    for mid in &parts[1..parts.len() - 1] {
        let Some(pos) = rest.find(mid) else {
            return false;
        };
        rest = &rest[pos + mid.len()..];
    }
    parts.last().is_none_or(|last| rest.ends_with(last))
}

/// Resolves a single host alias via `store.custom` or `ssh -G -- <alias>`.
pub(crate) fn resolve_host(
    alias: &str,
    store: &ssh::SshStore,
    manifest_key: Option<&str>,
) -> Result<HostInfo, String> {
    let default_known = default_known_hosts_path()?;
    let (resolved, is_custom) = if let Some(custom) = store.custom.get(alias) {
        let target = ssh::HostTarget::new(&custom.hostname, custom.port)?;
        let mut id_files = Vec::new();
        if let Some(k) = &custom.key {
            id_files.push(k.clone());
        }
        id_files.extend(default_identity_files());
        (
            ssh::ResolvedHost {
                alias: alias.to_owned(),
                target,
                user: custom.user.clone(),
                identity_files: id_files,
                known_hosts_files: vec![
                    default_known.display().to_string(),
                    "/etc/ssh/ssh_known_hosts".to_owned(),
                ],
                proxy: None,
            },
            true,
        )
    } else if alias.starts_with('[') {
        let target = ssh::HostTarget::parse(alias)?;
        (
            ssh::ResolvedHost {
                alias: target.host.clone(),
                target,
                user: None,
                identity_files: default_identity_files(),
                known_hosts_files: vec![
                    default_known.display().to_string(),
                    "/etc/ssh/ssh_known_hosts".to_owned(),
                ],
                proxy: None,
            },
            false,
        )
    } else {
        (run_ssh_g(alias)?, false)
    };

    let key = if let Some(k) = manifest_key {
        let expanded = PathBuf::from(seed::expand_home(k)?);
        expanded.is_file().then_some(expanded)
    } else {
        first_existing_key(&resolved.identity_files)
    };

    let mut known_files: Vec<PathBuf> = resolved
        .known_hosts_files
        .iter()
        .filter_map(|p| seed::expand_home(p).ok().map(PathBuf::from))
        .collect();
    if known_files.is_empty() {
        known_files.push(default_known);
    }

    let trusted = !find_known_host_lines(&resolved.target, &known_files)?.is_empty();
    let is_default = store.defaults.iter().any(|h| h == alias);

    Ok(HostInfo {
        alias: resolved.alias,
        target: resolved.target,
        user: resolved.user,
        key,
        trusted,
        proxy: resolved.proxy,
        is_default,
        is_custom,
        known_hosts_files: known_files,
    })
}

fn default_identity_files() -> Vec<String> {
    [
        "~/.ssh/id_ed25519",
        "~/.ssh/id_ecdsa",
        "~/.ssh/id_rsa",
        "~/.ssh/id_ed25519_sk",
        "~/.ssh/id_ecdsa_sk",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn default_known_hosts_path() -> Result<PathBuf, String> {
    seed::expand_home("~/.ssh/known_hosts").map(PathBuf::from)
}

fn run_ssh_g(alias: &str) -> Result<ssh::ResolvedHost, String> {
    if !ssh::is_safe_token(alias) {
        return Err(format!("invalid SSH host alias: {alias:?}"));
    }
    let mut cmd = Command::new("ssh");
    cmd.arg("-G");
    if let Ok(cfg) = seed::expand_home("~/.ssh/config") {
        let cfg = PathBuf::from(cfg);
        if cfg.is_file() {
            cmd.arg("-F").arg(cfg);
        }
    }
    let output = cmd
        .args(["--", alias])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run ssh -G: {e}"))?;
    if !output.status.success() {
        return Err(format!("ssh -G {alias} failed"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    ssh::parse_ssh_g(alias, &stdout)
}

fn first_existing_key(candidates: &[String]) -> Option<PathBuf> {
    for raw in candidates {
        let Ok(expanded) = seed::expand_home(raw) else {
            continue;
        };
        let path = PathBuf::from(expanded);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn find_known_host_lines(
    target: &ssh::HostTarget,
    files: &[PathBuf],
) -> Result<Vec<String>, String> {
    let pattern = target.known_hosts_pattern();
    let mut lines = Vec::new();
    let mut seen = BTreeSet::new();
    for file in files {
        if !file.is_file() {
            continue;
        }
        let found = Command::new("ssh-keygen")
            .arg("-F")
            .arg(&pattern)
            .arg("-f")
            .arg(file)
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run ssh-keygen: {e}"))?;
        let stdout = String::from_utf8_lossy(&found.stdout);
        for line in ssh::known_host_lines(&stdout) {
            if seen.insert(line.to_owned()) {
                lines.push(line.to_owned());
            }
        }
    }
    Ok(lines)
}

/// Fetches a host's public keys with `ssh-keyscan` and computes SHA-256 fingerprints.
pub(crate) fn scan_host_keys(target: &ssh::HostTarget) -> Result<ScannedKeys, String> {
    let output = Command::new("ssh-keyscan")
        .args([
            "-T",
            "5",
            "-p",
            &target.port.to_string(),
            "--",
            &target.host,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run ssh-keyscan: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut raw_lines = String::new();
    for line in ssh::known_host_lines(&stdout) {
        raw_lines.push_str(line);
        raw_lines.push('\n');
    }
    if raw_lines.is_empty() {
        return Err(format!(
            "could not reach {target} to fetch host keys (check network or port)"
        ));
    }

    let mut keygen = Command::new("ssh-keygen")
        .args(["-lf", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run ssh-keygen: {e}"))?;
    if let Some(mut stdin) = keygen.stdin.take() {
        stdin
            .write_all(raw_lines.as_bytes())
            .map_err(|e| format!("cannot pipe keys to ssh-keygen: {e}"))?;
    }
    let fp_out = keygen
        .wait_with_output()
        .map_err(|e| format!("ssh-keygen failed: {e}"))?;
    if !fp_out.status.success() {
        return Err(format!("could not compute fingerprints for {target}"));
    }
    let fingerprints = String::from_utf8_lossy(&fp_out.stdout).into_owned();
    Ok(ScannedKeys {
        target: target.clone(),
        raw_lines,
        fingerprints,
    })
}

/// Appends verified `raw_lines` (the exact bytes shown to the user) to `~/.ssh/known_hosts`.
pub(crate) fn append_known_hosts(raw_lines: &str) -> Result<PathBuf, String> {
    let known = default_known_hosts_path()?;
    if let Some(parent) = known.parent()
        && !parent.exists()
    {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o644)
        .open(&known)
        .map_err(|e| format!("cannot open {}: {e}", known.display()))?;
    file.write_all(raw_lines.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", known.display()))?;
    Ok(known)
}

/// Scans `target`, shows SHA-256 fingerprints in a confirmation screen, and
/// appends the exact scanned keys to `~/.ssh/known_hosts` if accepted.
pub(crate) fn trust_interactive(target: &ssh::HostTarget) -> Result<bool, String> {
    let scanned = scan_host_keys(target)?;
    let known = default_known_hosts_path()?;
    let prompt = ssh::format_trust_prompt(
        &scanned.target,
        &scanned.fingerprints,
        &known.display().to_string(),
    );
    if !panel::confirm(&prompt)? {
        return Ok(false);
    }
    append_known_hosts(&scanned.raw_lines)?;
    Ok(true)
}

/// Creates `box_dir/ssh` and initializes empty `known_hosts` and `config` files.
pub(crate) fn prepare_dir(box_dir: &Path) -> Result<PathBuf, String> {
    let ssh_dir = paths::box_ssh_dir(box_dir);
    let keys_dir = ssh_dir.join(KEYS_DIR);
    std::fs::create_dir_all(&keys_dir)
        .map_err(|e| format!("cannot create {}: {e}", keys_dir.display()))?;
    for file in [KNOWN_HOSTS, CONFIG] {
        let path = ssh_dir.join(file);
        if !path.exists() {
            std::fs::write(&path, "")
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
    }
    Ok(ssh_dir)
}

/// Prepares `box_dir/ssh` and starts a per-box `ssh-agent` when `aliases` is non-empty.
/// When `aliases` is empty, no `ssh-agent` process is started, but `box_dir/ssh` is
/// still mounted read-only so live grants from the TUI take effect immediately.
pub(crate) fn start_for_box(
    aliases: &[String],
    manifest_key: Option<&str>,
    box_dir: &Path,
    interactive: bool,
) -> Result<Agent, String> {
    let ssh_dir = prepare_dir(box_dir)?;
    if aliases.is_empty() {
        return Ok(Agent {
            process: None,
            lent: spec::SshAgent {
                dir: ssh_dir,
                hosts: Vec::new(),
            },
        });
    }

    let store = try_read_store()?;
    let resolved = resolve_and_verify(aliases, &store, manifest_key, interactive)?;
    let socket = ssh_dir.join(SOCKET);
    let mut process = spawn_agent(&socket)?;
    if let Err(e) = sync_box_ssh(&ssh_dir, &resolved, true) {
        let _ = process.kill();
        let _ = process.wait();
        let _ = std::fs::remove_file(&socket);
        return Err(e);
    }
    let hosts = resolved.iter().map(|r| r.info.alias.clone()).collect();
    Ok(Agent {
        process: Some(process),
        lent: spec::SshAgent {
            dir: ssh_dir,
            hosts,
        },
    })
}

/// Updates a running box's `box_dir/ssh/` files and `ssh-agent` identities live.
pub(crate) fn apply_live(
    box_dir: &Path,
    aliases: &[String],
    manifest_key: Option<&str>,
) -> Result<(), String> {
    let ssh_dir = paths::box_ssh_dir(box_dir);
    let ctl = paths::box_ctl(box_dir);
    if aliases.is_empty() {
        clear_box_ssh(&ssh_dir)?;
        let _ = send_ctl(&ctl, "ssh-stop");
        return Ok(());
    }
    let store = try_read_store()?;
    let resolved = resolve_and_verify(aliases, &store, manifest_key, false)?;
    send_ctl(&ctl, "ssh-ensure")?;
    sync_box_ssh(&ssh_dir, &resolved, true)
}

struct VerifiedGrant {
    info: HostInfo,
    key: PathBuf,
    known_lines: Vec<String>,
}

fn resolve_and_verify(
    aliases: &[String],
    store: &ssh::SshStore,
    manifest_key: Option<&str>,
    interactive: bool,
) -> Result<Vec<VerifiedGrant>, String> {
    let mut out = Vec::with_capacity(aliases.len());
    for alias in aliases {
        let info = resolve_host(alias, store, manifest_key)?;
        if let Some(proxy) = &info.proxy {
            return Err(format!(
                "{alias} uses {proxy}, which wormhole does not allow inside a box"
            ));
        }
        let key = info.key.clone().ok_or_else(|| {
            if let Some(explicit) = manifest_key {
                format!("SSH key {explicit} for {alias} does not exist")
            } else {
                format!("no SSH private key found for {alias}")
            }
        })?;
        let mut lines = find_known_host_lines(&info.target, &info.known_hosts_files)?;
        if lines.is_empty() {
            if interactive && trust_interactive(&info.target)? {
                let default_known = default_known_hosts_path()?;
                lines = find_known_host_lines(&info.target, &[default_known])?;
            }
            if lines.is_empty() {
                return Err(format!(
                    "{} is not in known_hosts, so the box's agent could not tell it from any \
                     other server; trust it in the panel (ssh tab -> t) or run `wormhole ssh trust {}`",
                    info.target, info.alias
                ));
            }
        }
        out.push(VerifiedGrant {
            info,
            key,
            known_lines: lines,
        });
    }
    Ok(out)
}

fn clear_box_ssh(ssh_dir: &Path) -> Result<(), String> {
    replace_file(&ssh_dir.join(CONFIG), "")?;
    replace_file(&ssh_dir.join(KNOWN_HOSTS), "")?;
    let keys_dir = ssh_dir.join(KEYS_DIR);
    if let Ok(entries) = std::fs::read_dir(&keys_dir) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

fn sync_box_ssh(ssh_dir: &Path, grants: &[VerifiedGrant], sync_agent: bool) -> Result<(), String> {
    // Write known_hosts atomically first so `ssh-add -H` reads the exact set.
    let mut known_text = String::new();
    let mut seen_lines = BTreeSet::new();
    for g in grants {
        for line in &g.known_lines {
            if seen_lines.insert(line.as_str()) {
                known_text.push_str(line);
                known_text.push('\n');
            }
        }
    }
    let known_hosts_path = ssh_dir.join(KNOWN_HOSTS);
    replace_file(&known_hosts_path, &known_text)?;

    // Group destination constraints by private key path.
    let mut by_key: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for g in grants {
        let pattern = g.info.target.known_hosts_pattern();
        let entry = by_key.entry(g.key.clone()).or_default();
        if !entry.contains(&pattern) {
            entry.push(pattern);
        }
    }

    // Write public key files into box_dir/ssh/keys/<n>.pub (never private keys).
    let keys_dir = ssh_dir.join(KEYS_DIR);
    std::fs::create_dir_all(&keys_dir)
        .map_err(|e| format!("cannot create {}: {e}", keys_dir.display()))?;
    let mut pub_map: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (idx, key_path) in by_key.keys().enumerate() {
        if let Some(pub_content) = read_or_derive_pub_key(key_path) {
            let file_name = format!("{idx}.pub");
            replace_file(&keys_dir.join(&file_name), pub_content)?;
            pub_map.insert(
                key_path.clone(),
                format!("{}/{KEYS_DIR}/{file_name}", ssh::DIR_IN_BOX),
            );
        }
    }

    // Load keys into the box's ssh-agent with per-key destination constraints.
    if sync_agent {
        let socket = ssh_dir.join(SOCKET);
        let _ = Command::new("ssh-add")
            .arg("-D")
            .env(ssh::AUTH_SOCK, &socket)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        for (key_path, patterns) in &by_key {
            add_key(key_path, patterns, &known_hosts_path, &socket)?;
        }
    }

    // Write sanitized ssh_config atomically.
    let rendered_hosts: Vec<ssh::GrantedHost> = grants
        .iter()
        .map(|g| ssh::GrantedHost {
            alias: g.info.alias.clone(),
            target: g.info.target.clone(),
            user: g.info.user.clone(),
            pub_key_in_box: pub_map.get(&g.key).cloned(),
        })
        .collect();
    replace_file(
        &ssh_dir.join(CONFIG),
        ssh::render_box_config(&rendered_hosts),
    )
}

fn read_or_derive_pub_key(private_key: &Path) -> Option<String> {
    let mut pub_os = private_key.as_os_str().to_os_string();
    pub_os.push(".pub");
    let pub_path = PathBuf::from(pub_os);
    if let Ok(text) = std::fs::read_to_string(&pub_path)
        && !text.trim().is_empty()
    {
        return Some(text);
    }
    let out = Command::new("ssh-keygen")
        .args(["-y", "-P", "", "-f"])
        .arg(private_key)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        .filter(|s| !s.trim().is_empty())
}

pub(crate) fn spawn_agent(socket: &Path) -> Result<Child, String> {
    let _ = std::fs::remove_file(socket);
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

fn add_key(key: &Path, hosts: &[String], known_hosts: &Path, socket: &Path) -> Result<(), String> {
    let added = Command::new("ssh-add")
        .args(ssh::add_args(utf8(key)?, hosts, utf8(known_hosts)?))
        .env(ssh::AUTH_SOCK, socket)
        .status()
        .map_err(|e| format!("cannot run ssh-add: {e}"))?;
    if added.success() {
        Ok(())
    } else {
        Err(format!(
            "cannot lend {} to the box: ssh-add failed",
            key.display()
        ))
    }
}

/// Sends a control command (`ssh-ensure` or `ssh-stop`) to a running box's `ctl.sock`.
pub(crate) fn send_ctl(ctl_path: &Path, cmd: &str) -> Result<(), String> {
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(ctl_path)
        .map_err(|e| format!("cannot reach running box control socket: {e}"))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
    writeln!(stream, "{cmd}").map_err(|e| format!("cannot send control command: {e}"))?;
    let mut reply = String::new();
    std::io::BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|e| format!("cannot read control reply: {e}"))?;
    let reply = reply.trim();
    if reply == "ok" {
        Ok(())
    } else if let Some(err) = reply.strip_prefix("err:") {
        Err(err.trim().to_owned())
    } else {
        Err(format!("unexpected control reply: {reply:?}"))
    }
}

/// `wormhole ssh`: list, trust, default, add, remove, grant.
pub(crate) fn ssh_cmd(args: &[String]) -> ! {
    use wormhole_core::help;

    let strings: Vec<&str> = args.iter().map(String::as_str).collect();
    match strings.as_slice() {
        ["list"] | [] => {
            let hosts = discover_hosts().unwrap_or_else(|e| crate::fail(&e));
            if hosts.is_empty() {
                println!("no SSH hosts found in ~/.ssh/config; run `wormhole ssh add HOST`");
            }
            for h in hosts {
                let target = format_target(&h);
                let trust = if h.proxy.is_some() {
                    "proxy"
                } else if h.trusted {
                    "trusted"
                } else {
                    "untrusted"
                };
                let def = if h.is_default { "default" } else { "-" };
                println!("{:<20} {:<30} {:<10} {def}", h.alias, target, trust);
            }
        }
        ["trust", alias] => {
            let store = try_read_store().unwrap_or_else(|e| crate::fail(&e));
            let info = resolve_host(alias, &store, None).unwrap_or_else(|e| crate::fail(&e));
            match trust_interactive(&info.target) {
                Ok(true) => println!("{} trusted in ~/.ssh/known_hosts", info.target),
                Ok(false) => println!("cancelled; {} not trusted", info.target),
                Err(e) => crate::fail(&e),
            }
        }
        ["default", alias] => {
            let now = toggle_default(alias).unwrap_or_else(|e| crate::fail(&e));
            if now {
                println!("{alias} added to default SSH hosts");
            } else {
                println!("{alias} removed from default SSH hosts");
            }
        }
        ["add", spec] => {
            let alias = add_custom(spec).unwrap_or_else(|e| crate::fail(&e));
            println!("added custom SSH host {alias}");
        }
        ["remove", alias] => {
            remove_custom(alias).unwrap_or_else(|e| crate::fail(&e));
            println!("removed SSH host {alias}");
        }
        ["grant", id, hosts @ ..] => {
            let data_home = crate::data_home();
            let host_list: Vec<String> = hosts.iter().map(|s| (*s).to_owned()).collect();
            let store = try_read_store().unwrap_or_else(|e| crate::fail(&e));
            for alias in &host_list {
                let info = resolve_host(alias, &store, None).unwrap_or_else(|e| crate::fail(&e));
                if !info.trusted && crate::roles::someone_is_present() {
                    match trust_interactive(&info.target) {
                        Ok(true) => {}
                        Ok(false) => crate::fail(&format!("cancelled trusting {}", info.target)),
                        Err(e) => crate::fail(&e),
                    }
                }
            }
            set_box_ssh(&data_home, id, host_list.clone()).unwrap_or_else(|e| crate::fail(&e));
            if host_list.is_empty() {
                println!("box {id}: SSH access cleared");
            } else {
                println!("box {id}: SSH hosts set to {}", host_list.join(", "));
            }
        }
        _ => crate::usage(&help::usage("ssh")),
    }
    std::process::exit(0)
}

pub(crate) fn format_target(h: &HostInfo) -> String {
    match &h.user {
        Some(u) => format!("{u}@{}", h.target),
        None => h.target.to_string(),
    }
}

/// Converts discovered host info into TUI rows for `Tab::Ssh`.
pub(crate) fn to_tui_rows(hosts: &[HostInfo]) -> Vec<wormhole_core::tui::SshRowInfo> {
    hosts
        .iter()
        .map(|h| wormhole_core::tui::SshRowInfo {
            alias: h.alias.clone(),
            target: format_target(h),
            key: h.key.as_ref().map(|p| p.display().to_string()),
            trusted: h.trusted,
            proxy: h.proxy.clone(),
            is_default: h.is_default,
            is_custom: h.is_custom,
        })
        .collect()
}

/// Updates a box's host-side `ssh_hosts` record and live-applies if the box is running.
pub(crate) fn set_box_ssh(data_home: &Path, id: &str, hosts: Vec<String>) -> Result<(), String> {
    let (found, _, _) = crate::lifecycle::find_targets(
        data_home,
        Path::new(""),
        std::slice::from_ref(&id.to_owned()),
    )?;
    let target = found
        .first()
        .ok_or_else(|| wormhole_core::home::no_box_found(id))?;
    let mut record = target
        .record
        .clone()
        .ok_or_else(|| format!("box {id} has no readable record"))?;
    record.ssh_hosts = Some(hosts.clone());
    crate::records::write_box_record(data_home, &record)?;
    let (live, _) = crate::records::live_boxes(data_home)?;
    if let Some(entry) = live.iter().find(|e| e.box_id == record.id) {
        let box_dir = paths::box_dir(data_home, entry.pid);
        apply_live(&box_dir, &hosts, None)?;
        if !hosts.is_empty() {
            ensure_ssh_env(&box_dir)?;
        }
    }
    Ok(())
}

/// A live grant makes a new session need the agent socket even when the
/// box started without one. The running agent keeps its own environment;
/// later attaches read this file.
fn ensure_ssh_env(box_dir: &Path) -> Result<(), String> {
    let file = paths::baked_env(box_dir);
    if !file.is_file() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let mut baked = boxenv::parse(&text)?;
    if !baked.contains_key(ssh::AUTH_SOCK) {
        baked.insert(
            ssh::AUTH_SOCK.to_owned(),
            boxenv::Var {
                value: ssh::AGENT_IN_BOX.to_owned(),
                source: boxenv::Source::Fixed,
                secret: false,
            },
        );
        crate::records::write_baked_env(box_dir, &baked);
    }
    Ok(())
}

/// Builds the per-box SSH checklist items for `id`.
pub(crate) fn box_ssh_checklist(
    data_home: &Path,
    id: &str,
) -> Result<Vec<wormhole_core::tui::CheckItem>, String> {
    use wormhole_core::tui::{CheckItem, Tone};

    let hosts = discover_hosts()?;
    let store = try_read_store()?;
    let kept = crate::records::kept_boxes(data_home)?;
    let record = kept
        .records
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| wormhole_core::home::no_box_found(id))?;
    let active = ssh::effective_hosts(record.ssh_hosts.as_deref(), &store.defaults, &[]);
    Ok(hosts
        .into_iter()
        .map(|h| {
            let checked = active.iter().any(|a| a == &h.alias);
            let status = if h.proxy.is_some() {
                " [proxy unsupported]"
            } else if h.trusted {
                ""
            } else {
                " [untrusted]"
            };
            let detail = format!("{}{status}", format_target(&h));
            let tone = if h.proxy.is_some() {
                Tone::Bad
            } else if h.trusted {
                Tone::Good
            } else {
                Tone::Dim
            };
            CheckItem {
                key: h.alias.clone(),
                label: h.alias,
                detail,
                checked,
                tone,
            }
        })
        .collect())
}

/// Scans `alias` and returns `(confirmation_prompt, raw_known_hosts_lines)`.
pub(crate) fn scan_for_panel(alias: &str) -> Result<(String, String), String> {
    let store = try_read_store()?;
    let info = resolve_host(alias, &store, None)?;
    let scanned = scan_host_keys(&info.target)?;
    let known = default_known_hosts_path()?;
    let prompt = ssh::format_trust_prompt(
        &scanned.target,
        &scanned.fingerprints,
        &known.display().to_string(),
    );
    Ok((prompt, scanned.raw_lines))
}

/// Returns which aliases in `aliases` are not yet present in `known_hosts`.
pub(crate) fn untrusted_aliases(aliases: &[String]) -> Vec<String> {
    let Ok(store) = try_read_store() else {
        return Vec::new();
    };
    aliases
        .iter()
        .filter(|alias| resolve_host(alias, &store, None).is_ok_and(|info| !info.trusted))
        .cloned()
        .collect()
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn multi_key_agent_constrains_each_key_and_renders_config() {
        let dir = tempfile::tempdir().expect("temp dir");
        let key_a = keygen(dir.path(), "id_a");
        let key_b = keygen(dir.path(), "id_b");
        let host_a = keygen(dir.path(), "host_a");
        let host_b = keygen(dir.path(), "host_b");
        let known = dir.path().join("known_hosts");
        std::fs::write(
            &known,
            format!(
                "github.com {}[185.114.48.232]:2222 {}",
                pub_line(&host_a),
                pub_line(&host_b)
            ),
        )
        .expect("write known_hosts");

        let box_dir = dir.path().join("box");
        let ssh_dir = prepare_dir(&box_dir).expect("prepare");
        let socket = ssh_dir.join(SOCKET);
        let mut proc = spawn_agent(&socket).expect("agent");

        let grants = vec![
            VerifiedGrant {
                info: HostInfo {
                    alias: "github.com".to_owned(),
                    target: ssh::HostTarget::new("github.com", 22).expect("t"),
                    user: Some("git".to_owned()),
                    key: Some(key_a.clone()),
                    trusted: true,
                    proxy: None,
                    is_default: true,
                    is_custom: false,
                    known_hosts_files: vec![known.clone()],
                },
                key: key_a.clone(),
                known_lines: find_known_host_lines(
                    &ssh::HostTarget::new("github.com", 22).expect("t"),
                    std::slice::from_ref(&known),
                )
                .expect("find"),
            },
            VerifiedGrant {
                info: HostInfo {
                    alias: "prod".to_owned(),
                    target: ssh::HostTarget::new("185.114.48.232", 2222).expect("t"),
                    user: Some("deploy".to_owned()),
                    key: Some(key_b.clone()),
                    trusted: true,
                    proxy: None,
                    is_default: false,
                    is_custom: false,
                    known_hosts_files: vec![known.clone()],
                },
                key: key_b.clone(),
                known_lines: find_known_host_lines(
                    &ssh::HostTarget::new("185.114.48.232", 2222).expect("t"),
                    std::slice::from_ref(&known),
                )
                .expect("find"),
            },
        ];

        sync_box_ssh(&ssh_dir, &grants, true).expect("sync");

        let listed = Command::new("ssh-add")
            .arg("-L")
            .env(ssh::AUTH_SOCK, &socket)
            .output()
            .expect("ssh-add -L");
        let listed_str = String::from_utf8_lossy(&listed.stdout);
        for key in [&key_a, &key_b] {
            let p = pub_line(key);
            let field = p.split(' ').nth(1).expect("key field");
            assert!(listed_str.contains(field), "missing key in agent");
        }

        // Signing without a bound host is refused.
        let message = dir.path().join("message");
        std::fs::write(&message, "hi").expect("write");
        let signed = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-n", "file", "-f"])
            .arg(key_a.with_extension("pub"))
            .arg(&message)
            .env(ssh::AUTH_SOCK, &socket)
            .stderr(Stdio::null())
            .status()
            .expect("ssh-keygen");
        assert!(!signed.success(), "agent signed for no named host");

        let cfg = std::fs::read_to_string(ssh_dir.join(CONFIG)).expect("config");
        assert!(cfg.contains("Host prod 185.114.48.232"), "{cfg}");
        assert!(cfg.contains("Port 2222"), "{cfg}");
        assert!(cfg.contains("User deploy"), "{cfg}");
        assert!(cfg.contains("IdentitiesOnly yes"), "{cfg}");

        let _ = proc.kill();
        let _ = proc.wait();
    }

    #[test]
    fn glob_match_works_for_include_patterns() {
        assert!(glob_match("*.conf", "work.conf"));
        assert!(glob_match("work-*.conf", "work-prod.conf"));
        assert!(!glob_match("*.conf", "work.txt"));
        assert!(glob_match("*", "anything"));
    }
}
