//! Fetches a base and its artifacts, once each, and moves trees on disk.
//! Fetching uses `curl` and extraction uses `tar`, so the host's CA
//! store, proxy settings and tar quirks are theirs to handle. The digest
//! is checked here, in process, before anything is extracted.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256};
use wormhole_core::manifest::Manifest;
use wormhole_core::paths;

/// The extracted base, cached under its digest.
pub fn ensure_base(manifest: &Manifest, data_home: &Path) -> Result<PathBuf, String> {
    let base = paths::base_dir(data_home, &manifest.image.base_sha256);
    if base.is_dir() {
        return Ok(base);
    }

    let partial = paths::partial(&base);
    remove(&partial)?;
    create(&partial)?;

    let tarball = partial.join("rootfs.tar");
    let tree = partial.join("tree");
    println!("fetching {}", manifest.image.base);
    fetch(&manifest.image.base, &tarball, &RETRY_PAUSES)?;
    verify(&tarball, &manifest.image.base_sha256, "rootfs")?;
    create(&tree)?;
    extract(&tarball, &tree)?;

    finish(&root_of(&tree), &base)?;
    remove(&partial)?;
    Ok(base)
}

/// Arch's bootstrap keeps its root one folder down, in `root.x86_64`,
/// beside two files that describe it. `symlink_metadata`: a link by that
/// name is a file of the rootfs, never a way out of it.
fn root_of(tree: &Path) -> PathBuf {
    let wrapped = tree.join(format!("root.{}", std::env::consts::ARCH));
    if wrapped.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        wrapped
    } else {
        tree.to_owned()
    }
}

/// One artifact, fetched on the host and cached under its digest.
pub fn ensure_artifact(url: &str, sha256: &str, data_home: &Path) -> Result<PathBuf, String> {
    let file = paths::artifact_file(data_home, sha256);
    if file.is_file() {
        return Ok(file);
    }

    let partial = paths::partial(&file);
    let _ = fs::remove_file(&partial);
    create(&paths::artifacts_dir(data_home))?;
    println!("fetching {url}");
    fetch(url, &partial, &RETRY_PAUSES)?;
    verify(&partial, sha256, "artifact")?;
    // Not left to curl's umask: bytes off the network must not be
    // runnable until a recipe copies them on purpose.
    fs::set_permissions(&partial, fs::Permissions::from_mode(0o444))
        .map_err(|e| format!("cannot seal {}: {e}", partial.display()))?;
    finish(&partial, &file)
}

/// Replaces whatever was at `target`.
pub fn copy(from: &Path, target: &Path) -> Result<(), String> {
    remove(target)?;
    if let Some(parent) = target.parent() {
        create(parent)?;
    }
    run(
        Command::new("cp")
            .args(["--archive", "--reflink=auto"])
            .arg(from)
            .arg(target),
        "copy the image",
    )
}

/// Until this rename nothing can take a half-built tree for a usable
/// one. A tree is opened up first, so every copy of it and its removal
/// need nothing more than its owner.
pub fn finish(partial: &Path, final_dir: &Path) -> Result<PathBuf, String> {
    if fs::symlink_metadata(partial).is_ok_and(|meta| meta.is_dir()) {
        open_up(partial).map_err(|e| format!("cannot open up {}: {e}", partial.display()))?;
    }
    if let Some(parent) = final_dir.parent() {
        create(parent)?;
    }
    fs::rename(partial, final_dir)
        .map_err(|e| format!("cannot move into {}: {e}", final_dir.display()))?;
    Ok(final_dir.to_owned())
}

/// `remove`, for the callers with nowhere to put a failure.
pub fn discard(path: &Path) {
    let _ = remove(path);
}

/// `discard` without waiting, in a process of its own. Never a thread:
/// wormhole forks into namespaces, which needs a process with one thread,
/// and a thread would end with the command before the tree was gone.
pub fn discard_detached(path: &Path) {
    use std::process::Stdio;
    let _ = Command::new("sh")
        // `remove_tree`'s rule in shell: `chmod -R` follows no link it meets.
        .args([
            "-c",
            "{ rm -rf -- \"$1\" || { chmod -R u+rwx -- \"$1\"; rm -rf -- \"$1\"; }; } 2>/dev/null &",
            "sh",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The waits before each try after the first.
const RETRY_PAUSES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

/// The Arch archive is one server that drops or stalls a transfer now and
/// then. A stall is a failure, and a failure a retry can fix is retried,
/// once after each of `pauses`.
fn fetch(url: &str, target: &Path, pauses: &[Duration]) -> Result<(), String> {
    let mut pauses = pauses.iter();
    loop {
        let output = Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--speed-limit", "1024", "--speed-time", "30"])
            .args(["--write-out", "%{http_code}"])
            .arg("--output")
            .arg(target)
            .arg(url)
            .output()
            .map_err(|e| format!("cannot fetch {url}: {e}; is curl installed?"))?;
        if output.status.success() {
            return Ok(());
        }
        let http = String::from_utf8_lossy(&output.stdout);
        let again = output
            .status
            .code()
            .is_some_and(|status| wormhole_core::transfer::worth_another_try(status, http.trim()));
        let Some(pause) = again.then(|| pauses.next()).flatten() else {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!("cannot fetch {url}: {}", detail.trim()));
        };
        println!("fetching {url} broke off; trying again");
        std::thread::sleep(*pause);
    }
}

/// The only thing between a manifest and arbitrary code in the box. One
/// body, so the base and every artifact are held to one rule.
fn verify(file: &Path, expected: &str, what: &str) -> Result<(), String> {
    let bytes = fs::File::open(file).map_err(|e| format!("cannot read the fetched {what}: {e}"))?;
    let mut hasher = Sha256::new();
    let mut reader = std::io::BufReader::new(bytes);
    std::io::copy(&mut reader, &mut hasher)
        .map_err(|e| format!("cannot hash the fetched {what}: {e}"))?;
    let found = format!("{:x}", hasher.finalize());
    if found == expected {
        Ok(())
    } else {
        Err(format!(
            "{what} digest does not match the manifest\n  expected {expected}\n  found    {found}"
        ))
    }
}

/// The archive's `/dev` is skipped: its device nodes cannot be made
/// without privilege, and the box mounts its own.
fn extract(tarball: &Path, into: &Path) -> Result<(), String> {
    run(
        Command::new("tar")
            .arg("--extract")
            .arg("--auto-compress")
            .arg("--no-same-owner")
            // Arch's bootstrap names files of a read-only directory after
            // other members: its mode is set once everything is out.
            .arg("--delay-directory-restore")
            // Anchored: only the archive's own top-level `dev`, spelled
            // with or without the leading `./`.
            .args(["--anchored", "--exclude=./dev/*", "--exclude=dev/*"])
            .arg("--file")
            .arg(tarball)
            .arg("--directory")
            .arg(into),
        "extract the rootfs",
    )
}

pub fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|e| format!("cannot {what}: {e}; is it installed?"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    Err(format!("cannot {what}: {}", detail.trim()))
}

pub fn create(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

/// Makes a path not exist, file or directory. Absence is success.
pub fn remove(path: &Path) -> Result<(), String> {
    match remove_tree(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot clear {}: {e}", path.display())),
    }
}

/// A link itself, never what it leads to. A tree may hold directories its
/// owner cannot write into, as any agent can make in its home: those are
/// opened up, and only when the plain removal fails.
pub fn remove_tree(path: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path);
    }
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            open_up(path)?;
            fs::remove_dir_all(path)
        }
        done => done,
    }
}

/// Every directory becomes its owner's to change and every file its
/// owner's to read. Arch ships both kinds locked: `cadir` is `r-x`,
/// `dbus-daemon-launch-helper` is `--s--x---`. Group and other bits stay
/// as the package set them; links are never followed.
fn open_up(dir: &Path) -> std::io::Result<()> {
    add_mode(dir, 0o700)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            open_up(&entry.path())?;
        } else if kind.is_file() {
            add_mode(&entry.path(), 0o400)?;
        }
    }
    Ok(())
}

fn add_mode(path: &Path, bits: u32) -> std::io::Result<()> {
    let mode = fs::symlink_metadata(path)?.permissions().mode();
    if mode & bits == bits {
        return Ok(());
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode | bits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A directory its owner may not write into, as Arch's
    /// `/etc/ca-certificates/extracted/cadir` and as an agent can make in its home.
    fn locked(dir: &Path) -> PathBuf {
        let tree = dir.join("tree");
        let cadir = tree.join("etc/cadir");
        fs::create_dir_all(&cadir).expect("tree");
        fs::write(cadir.join("ca.pem"), "x").expect("file");
        fs::set_permissions(&cadir, fs::Permissions::from_mode(0o555)).expect("locked");
        tree
    }

    #[test]
    fn a_tree_goes_whatever_its_directories_allow() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tree = locked(dir.path());

        remove(&tree).expect("removed");

        assert!(!tree.exists());
    }

    #[test]
    fn a_detached_discard_takes_a_locked_tree_too() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tree = locked(dir.path());

        discard_detached(&tree);

        let deadline = Instant::now() + Duration::from_secs(10);
        while tree.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!tree.exists());
    }

    /// A server on loopback that drops its first `dropped` connections
    /// before a byte of the answer and serves `body` to the rest. Returns its
    /// URL and a receiver with one message per connection taken.
    fn flaky_server(dropped: usize, body: &'static [u8]) -> (String, mpsc::Receiver<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("address").port();
        let (taken, connections) = mpsc::channel();
        std::thread::spawn(move || {
            for (served, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { continue };
                let _ = taken.send(());
                if served < dropped {
                    continue;
                }
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let head = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        (format!("http://127.0.0.1:{port}/file"), connections)
    }

    #[test]
    fn a_dropped_download_is_fetched_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("fetched");
        let (url, _) = flaky_server(1, b"the real bytes");

        fetch(&url, &target, &[Duration::ZERO]).expect("fetched on the second try");

        assert_eq!(
            fs::read_to_string(&target).expect("fetched"),
            "the real bytes"
        );
    }

    #[test]
    fn a_download_that_keeps_breaking_is_tried_once_more_than_it_pauses() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (url, connections) = flaky_server(usize::MAX, b"");

        let fetched = fetch(&url, &dir.path().join("fetched"), &[Duration::ZERO; 2]);

        assert!(fetched.is_err(), "{fetched:?}");
        assert_eq!(connections.try_iter().count(), 3);
    }

    #[test]
    fn removing_a_tree_opens_up_nothing_a_link_leads_to() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tree = locked(dir.path());
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).expect("outside");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).expect("locked");
        std::os::unix::fs::symlink(&outside, tree.join("link")).expect("link");

        remove(&tree).expect("removed");

        let mode = fs::metadata(&outside)
            .expect("still there")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o555);
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).expect("unlocked");
    }
}
