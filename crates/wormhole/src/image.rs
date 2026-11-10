//! Fetches a base and its artifacts, once each, and moves trees on disk.
//! Fetching uses `curl` and extraction uses `tar`, so the host's CA
//! store, proxy settings and tar quirks are theirs to handle. The digest
//! is checked here, in process, before anything is extracted.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    println!("fetching {}", manifest.image.base);
    fetch(&manifest.image.base, &tarball)?;
    verify(&tarball, &manifest.image.base_sha256, "rootfs")?;
    extract(&tarball, &partial)?;
    remove_file(&tarball)?;

    finish(&partial, &base)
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
    fetch(url, &partial)?;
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
/// one.
pub fn finish(partial: &Path, final_dir: &Path) -> Result<PathBuf, String> {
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
        .args(["-c", "rm -rf -- \"$1\" &", "sh"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn fetch(url: &str, target: &Path) -> Result<(), String> {
    run(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location"])
            .arg("--output")
            .arg(target)
            .arg(url),
        &format!("fetch {url}"),
    )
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

/// `./dev` is skipped because its device nodes cannot be created without
/// privileges, and the box mounts its own `/dev` anyway.
fn extract(tarball: &Path, into: &Path) -> Result<(), String> {
    run(
        Command::new("tar")
            .arg("--extract")
            .arg("--auto-compress")
            .arg("--no-same-owner")
            .arg("--exclude=./dev/*")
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
    let gone = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match gone {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot clear {}: {e}", path.display())),
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))
}
