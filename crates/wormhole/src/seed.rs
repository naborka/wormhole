//! What a start writes into the box home before the agent runs: the
//! instructions, the preflight hook, the rules, the product's first-run
//! answers and its login.
//!
//! Both sides are confined. The home is the agent's, and a workspace's
//! manifest directory is the workspace, so neither may lead a read or a
//! write anywhere else on the host.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use wormhole_core::manifest;
use wormhole_core::product::{self, Product};
use wormhole_core::tui::PreviewFile;

use crate::DEFAULT_INSTRUCTIONS;
use crate::confined::Confined;

const PUBLIC: u32 = 0o644;
const PRIVATE: u32 = 0o600;

/// The files a recipe supplies, read once. The approval screen shows
/// these bytes and the box receives these bytes, never a second read.
#[derive(Debug, Default)]
pub(crate) struct SeededFiles {
    pub(crate) instructions: Option<TextFile>,
    pub(crate) preflight: Option<TextFile>,
    pub(crate) rules: Vec<RuleFile>,
    /// The rules folder and the names it held, so deleting a rule is a
    /// change the approval still sees.
    rules_dir: Option<(PathBuf, Vec<u8>)>,
}

#[derive(Debug)]
pub(crate) struct TextFile {
    /// Canonical path the bytes came from: what an approval names.
    pub(crate) path: PathBuf,
    /// The path as the manifest spells it.
    pub(crate) shown: String,
    pub(crate) text: String,
}

#[derive(Debug)]
pub(crate) struct RuleFile {
    pub(crate) path: PathBuf,
    pub(crate) shown: String,
    pub(crate) name: OsString,
    pub(crate) bytes: Vec<u8>,
}

impl SeededFiles {
    /// Reads every file the manifest names, confined beneath `dir`.
    pub(crate) fn read(dir: &Path, manifest: &manifest::Manifest) -> Result<Self, String> {
        let source = Confined::beneath(dir)?;
        let instructions = manifest
            .agent
            .instructions
            .as_deref()
            .map(|path| text_file(dir, &source, "instructions", path))
            .transpose()?;
        let preflight = manifest
            .agent
            .preflight
            .as_deref()
            .map(|path| text_file(dir, &source, "preflight hook", path))
            .transpose()?;
        let mut rules = Vec::new();
        let mut rules_dir_approval = None;
        if let Some(rules_dir) = &manifest.agent.rules {
            let entries = source.entries(rules_dir)?;
            let mut listing = Vec::new();
            for (name, is_file) in entries {
                let file = Path::new(rules_dir).join(&name);
                if !is_file {
                    return Err(format!(
                        "rules directory {rules_dir} holds {}, which is not a file",
                        file.display()
                    ));
                }
                listing.extend_from_slice(name.as_encoded_bytes());
                listing.push(0);
                let bytes = source.read(&file)?.unwrap_or_default();
                rules.push(RuleFile {
                    path: actual(dir, &file),
                    shown: file.display().to_string(),
                    name,
                    bytes,
                });
            }
            rules_dir_approval = Some((actual(dir, Path::new(rules_dir)), listing));
        }
        Ok(Self {
            instructions,
            preflight,
            rules,
            rules_dir: rules_dir_approval,
        })
    }

    /// What the approval screen shows, in the order the manifest lists them.
    pub(crate) fn preview_files(&self) -> Vec<PreviewFile> {
        let mut files = Vec::new();
        for file in [&self.preflight, &self.instructions].into_iter().flatten() {
            files.push(PreviewFile {
                path: file.shown.clone(),
                content: file.text.clone(),
            });
        }
        for rule in &self.rules {
            files.push(PreviewFile {
                path: rule.shown.clone(),
                content: String::from_utf8_lossy(&rule.bytes).into_owned(),
            });
        }
        files
    }

    /// `(file path, bytes)` every one of which the approval must cover.
    pub(crate) fn approval_files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        for file in [&self.preflight, &self.instructions].into_iter().flatten() {
            files.push((file.path.clone(), file.text.as_bytes().to_vec()));
        }
        for rule in &self.rules {
            files.push((rule.path.clone(), rule.bytes.clone()));
        }
        if let Some((path, listing)) = &self.rules_dir {
            files.push((path.clone(), listing.clone()));
        }
        files
    }
}

fn text_file(dir: &Path, source: &Confined, what: &str, path: &str) -> Result<TextFile, String> {
    let text = named(source, what, path)?;
    Ok(TextFile {
        path: actual(dir, Path::new(path)),
        shown: path.to_owned(),
        text,
    })
}

/// The real file behind a relative path inside `dir`, never a link out.
fn actual(dir: &Path, rel: &Path) -> PathBuf {
    std::fs::canonicalize(dir.join(rel)).unwrap_or_else(|_| dir.join(rel))
}

pub(crate) struct Seeds<'a> {
    pub(crate) manifest: &'a manifest::Manifest,
    /// `None` for a box that runs none.
    pub(crate) product: Option<&'static Product>,
    /// What the manifest names, read once before approval.
    pub(crate) files: &'a SeededFiles,
    pub(crate) workspace: &'a Path,
    pub(crate) credentials: manifest::Credentials,
}

/// Runs on every start, so nothing an earlier start seeded outlives the
/// manifest. Returns the host login files a `share` binds read-write, as
/// `(host file, path in the box home)`.
pub(crate) fn home(home: &Confined, seeds: &Seeds<'_>) -> Result<Vec<(String, String)>, String> {
    instructions(home, seeds)?;
    preflight(home, seeds)?;
    rules(home, seeds)?;
    product_config(home, seeds)?;
    for (target, content) in seeds.product.map_or(&[][..], |product| product.owned_files) {
        home.write(target, content.as_bytes(), PUBLIC)?;
    }
    credentials(home, seeds)
}

/// The text lands once, in `AGENTS.md` at the home root. The path the
/// product reads holds a pointer to it: an import line, or a symlink for
/// a product with no import syntax.
fn instructions(home: &Confined, seeds: &Seeds<'_>) -> Result<(), String> {
    let Some(product) = seeds.product else {
        return Ok(());
    };
    let target = product.instructions;
    let extra = seeds
        .files
        .instructions
        .as_ref()
        .map(|file| file.text.as_str());
    let text = product::compose_instructions(DEFAULT_INSTRUCTIONS, extra);
    home.write(product::INSTRUCTIONS_SEED, text.as_bytes(), PUBLIC)?;
    match product.pointer {
        product::Pointer::Import(line) => home.write(target, line.as_bytes(), PUBLIC),
        product::Pointer::Symlink => home.link(target, &product::pointer_link(target)),
    }
}

fn preflight(home: &Confined, seeds: &Seeds<'_>) -> Result<(), String> {
    match &seeds.files.preflight {
        Some(file) => home.write(manifest::PREFLIGHT_SEED, file.text.as_bytes(), PUBLIC),
        None => home.remove(manifest::PREFLIGHT_SEED),
    }
}

/// Flat on purpose: a rule is a file the instructions name by one path.
fn rules(home: &Confined, seeds: &Seeds<'_>) -> Result<(), String> {
    home.remove(manifest::RULES_SEED)?;
    for rule in &seeds.files.rules {
        home.write(
            Path::new(manifest::RULES_SEED).join(&rule.name),
            &rule.bytes,
            PUBLIC,
        )?;
    }
    Ok(())
}

/// A file the manifest names, which must be there.
fn named(source: &Confined, what: &str, path: &str) -> Result<String, String> {
    source
        .read_text(path)?
        .ok_or_else(|| format!("cannot read {what} {path}: no such file"))
}

/// Merged, never overwritten, so logins and the product's own choices in
/// the kept home survive. A login handed over carries the host's account
/// fields along, where the box has none of its own.
fn product_config(home: &Confined, seeds: &Seeds<'_>) -> Result<(), String> {
    let Some(product) = seeds.product else {
        return Ok(());
    };
    let workspace = seeds.workspace.display().to_string();
    for write in product.config_writes(&workspace, seeds.manifest.agent.model.as_deref()) {
        let existing = home.read_text(write.file)?;
        let host =
            if seeds.credentials == manifest::Credentials::None || write.login_fields.is_empty() {
                None
            } else {
                read_if_present(&host_home()?.join(write.file))?
            };
        let config =
            wormhole_core::seed::config_file(&write, existing.as_deref(), host.as_deref())?;
        home.write(write.file, config.as_bytes(), PUBLIC)?;
    }
    Ok(())
}

fn read_if_present(file: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

/// A `copy` is once: a box that already holds a login keeps it. A `share`
/// only needs something to mount on; the bind is the boundary's.
fn credentials(home: &Confined, seeds: &Seeds<'_>) -> Result<Vec<(String, String)>, String> {
    let mode = seeds.credentials;
    if mode == manifest::Credentials::None {
        return Ok(Vec::new());
    }
    let host = host_home()?;
    let Some(product) = seeds.product else {
        return Ok(Vec::new());
    };
    let mut shared = Vec::new();
    for file in product.credential_files {
        let source = host.join(file);
        if !source.is_file() {
            return Err(format!(
                "credentials = \"{mode}\", but the host has no {}; \
                 log in on the host first, or start with --credentials none",
                source.display()
            ));
        }
        let held = home.read(file)?;
        if mode == manifest::Credentials::Share {
            println!("credentials: sharing {} read-write", source.display());
            shared.push((source.display().to_string(), (*file).to_owned()));
            if held.is_none() {
                home.write(file, b"", PRIVATE)?;
            }
        } else if held.is_none_or(|login| login.is_empty()) {
            println!("credentials: copied {} into the box home", source.display());
            let login = std::fs::read(&source)
                .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
            home.write(file, &login, PRIVATE)?;
        }
    }
    Ok(shared)
}

/// The first of the paths distros keep the CA bundle at, resolved to the
/// real file so the mount cannot dangle.
pub(crate) fn host_ca(manifest: &manifest::Manifest) -> Result<Option<String>, String> {
    if !manifest.access.host_ca {
        return Ok(None);
    }
    let candidates = [
        "/etc/ssl/certs/ca-certificates.crt", // Debian, Arch, Alpine
        "/etc/pki/tls/certs/ca-bundle.crt",   // Fedora, RHEL
        "/etc/ssl/ca-bundle.pem",             // openSUSE
        "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem", // CentOS
        "/etc/ssl/cert.pem",                  // FreeBSD, macOS
    ];
    let found = candidates
        .iter()
        .find(|path| Path::new(path).is_file())
        .ok_or("[access] host_ca is set, but no CA bundle exists at any known host path")?;
    let real = std::fs::canonicalize(found)
        .map_err(|e| format!("cannot resolve the host CA bundle {found}: {e}"))?;
    Ok(Some(real.display().to_string()))
}

/// `~` in a manifest grant means the host's home.
pub(crate) fn expand_home(path: &str) -> Result<String, String> {
    match path.strip_prefix("~/") {
        Some(rest) => Ok(host_home()?.join(rest).display().to_string()),
        None => Ok(path.to_owned()),
    }
}

fn host_home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set, so the host's home cannot be found".to_owned())
}
