//! The box recipe, as written in `wormhole.toml`: parsing, validation and
//! the decisions that follow. Only `version` and `name` sit at the top
//! level. No two tables share a key spelling: TOML reads a key below a
//! header into that table, so a misplaced line must hit an unknown field.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use crate::product::{self, Product};

/// The only manifest version this build understands.
pub const VERSION: u32 = 1;

/// Length of a SHA-256 in hex.
const SHA256_HEX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    /// Shown in `wormhole ps` and the panel. Nothing functional hangs off it.
    #[serde(default)]
    pub name: Option<String>,
    pub image: Image,
    #[serde(default)]
    pub agent: Agent,
    #[serde(default)]
    pub access: Access,
    #[serde(default)]
    pub runtime: Runtime,
    #[serde(default)]
    pub limits: crate::limits::Limits,
    /// The box's whole environment, declared. Nothing else reaches it.
    #[serde(default)]
    pub env: BTreeMap<String, EnvVar>,
}

/// The digest of this table alone names the image: a change here rebuilds,
/// a change outside it never does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// URL of the base rootfs tarball.
    pub base: String,
    /// The tarball's SHA-256, lowercase hex. The build refuses anything else.
    pub base_sha256: String,
    /// pacman `Server` lines, replacing `/etc/pacman.d/mirrorlist` before
    /// anything is installed. Arch's bootstrap ships none enabled, so
    /// packages need this.
    #[serde(default)]
    pub package_sources: Vec<String>,
    /// pacman `CacheServer` lines: live mirrors asked first for a package,
    /// never for the list of packages, so the sources' day still decides
    /// every version. The archive is one slow server; a mirror is not.
    #[serde(default)]
    pub package_caches: Vec<String>,
    /// Packages for pacman, installed once when the image is built.
    #[serde(default)]
    pub packages: Vec<String>,
    /// Shell lines run inside the image after the packages, in order.
    #[serde(default)]
    pub build: Vec<String>,
    /// Written `[[image.artifact]]`, one table per file.
    #[serde(default, rename = "artifact")]
    pub artifacts: Vec<Artifact>,
}

/// Fetched on the host and bound into the build box read-only, so the box
/// opens no connection for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Any scheme `curl` speaks.
    pub url: String,
    /// Lowercase hex. A mismatch stops the build.
    pub sha256: String,
    /// Where the file appears in the build box. Under [`crate::mount_plan::BUILD_SCRATCH`],
    /// a tmpfs, so the finished image never carries the artifact itself.
    pub into: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    /// A string or a list of known names. Empty: the box runs none. A list is a
    /// choice at start. Named `run`, not `name`: two keys spelled alike in
    /// adjacent tables would let a misplaced line parse.
    #[serde(default, deserialize_with = "deserialize_run")]
    pub run: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// A file beside the manifest, appended after the built-in instructions so it wins.
    #[serde(default)]
    pub instructions: Option<String>,
    /// A script beside the manifest, run in the box before the agent. Seeded into
    /// the box home and run from there: the manifest's directory is not in the box.
    #[serde(default)]
    pub preflight: Option<String>,
    /// A directory beside the manifest, read on demand, not at start. Seeded
    /// into `rules/` at the box home, fresh on every start.
    #[serde(default)]
    pub rules: Option<String>,
    /// Whether a bare start in a workspace this role's boxes never ran in resumes one of them.
    #[serde(default)]
    pub resume: Resume,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resume {
    /// Only boxes that already ran in this workspace.
    #[default]
    Here,
    /// Any box of this role, wherever it last ran.
    Anywhere,
}

fn deserialize_run<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(name) => Ok(vec![name]),
        OneOrMany::Many(names) if names.is_empty() => Err(D::Error::custom(
            "run must name at least one agent; omit the key for none",
        )),
        OneOrMany::Many(names) => Ok(names),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    /// Host paths the box may read, as written. `~` is expanded by the
    /// caller; a relative path is in the workspace.
    #[serde(default)]
    pub grants: Vec<String>,
    /// The same, read-write.
    #[serde(default)]
    pub writable: Vec<String>,
    /// The one resolver the box uses, build and run alike. Absent: the host's
    /// own `/etc/resolv.conf`, bound read-only.
    #[serde(default)]
    pub dns: Option<IpAddr>,
    /// A start typed with `--credentials` beats this.
    #[serde(default)]
    pub credentials: Credentials,
    /// Adds the host's CA bundle to the box's trust, for networks that intercept
    /// TLS. Adds, never replaces. The host path is found at start, not written
    /// here, so a role stays host-independent. Reaches the build box too.
    #[serde(default)]
    pub host_ca: bool,
    #[serde(default)]
    pub network: Network,
    /// A host key the box may sign with, through an agent of its own. The key
    /// itself stays on the host.
    #[serde(default)]
    pub ssh: Option<Ssh>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// The private key's host path. `~` is expanded by the caller.
    /// When omitted, resolved from the host's `~/.ssh/config` via `ssh -G`.
    #[serde(default)]
    pub key: Option<String>,
    /// The only servers the agent signs for. Each must be in `known_hosts`
    /// (or trusted interactively): the constraint is checked against its key.
    pub hosts: Vec<String>,
}

/// What the box reaches over the network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// One of its own, through pasta: the internet, and nothing of this
    /// machine, its 127.0.0.1 included.
    #[default]
    Own,
    /// This machine's, with every service it runs.
    Host,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Credentials {
    /// Nothing seeded; the agent's own `/login` in the box fills the home.
    #[default]
    None,
    /// The host's credential files copied into the box home, once: a box
    /// that already has a login keeps it. The host copy is never written.
    Copy,
    /// The host's credential files bound read-write in the box home. One
    /// login; a host agent and a box refreshing at once can cost a `/login`.
    Share,
}

impl fmt::Display for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Credentials::None => write!(f, "none"),
            Credentials::Copy => write!(f, "copy"),
            Credentials::Share => write!(f, "share"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    /// `"readonly"` binds the cached image itself, with a tmpfs seeded from the
    /// image over `/etc` and `/var`: a faster start, and no package install at run time.
    #[serde(default)]
    pub rootfs: crate::run::RootMode,
}

/// Relative to the box home.
pub const PREFLIGHT_SEED: &str = ".wormhole/preflight";

/// Relative to the box home. Not a dotfile: the agent's instructions name it by a `~/` path.
pub const RULES_SEED: &str = "rules";

/// Fixed to the product this start bound, so a preflight hook can branch on it.
pub const RUN_ENV: &str = "WORMHOLE_RUN";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvVar {
    /// Used when no other source has a value. Empty is no default.
    #[serde(default)]
    pub default: String,
    /// The host's value is ignored. For what describes the box, not you: `SHELL`
    /// is a path inside the box.
    #[serde(default)]
    pub fixed: Option<String>,
    /// With no value anywhere, a start on a terminal asks once and keeps the
    /// answer host-side. Masked wherever it is printed.
    #[serde(default)]
    pub ask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    Syntax(String),
    Version(String),
    Sha256NotHex(String),
    ArtifactPath(String),
    ArtifactWithNoBuild(String),
    /// A `package_sources` line without `$repo`.
    PackageSource(String),
    /// `package_caches` with no `package_sources` to take the day's list from.
    CacheWithoutSource(String),
    UnknownProduct(String),
    DuplicateProduct(String),
    ModelOnManyRuns,
    ProductNotInRole {
        wanted: String,
        offered: Vec<String>,
    },
    /// A fixed variable that also carries `default`.
    EnvFixedConflict(String),
    /// `ask` beside `fixed` or `default`.
    EnvAskConflict(String),
    /// A variable wormhole sets for every box.
    EnvBoxOwn(String),
    NoProduct,
    RoleAndImage,
    /// A recipe was wanted and this manifest hands its box to a role.
    HandsToARole,
    /// `[access.ssh] hosts` empty, or holding what is not a bare host name.
    SshHosts(Vec<String>),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Syntax(detail) => write!(f, "wormhole.toml is not valid: {detail}"),
            ManifestError::HandsToARole => write!(
                f,
                "this wormhole.toml hands its box to a role rather than describing one, \
                 and a role cannot hand over again — give it an `[image]` of its own"
            ),
            ManifestError::RoleAndImage => write!(
                f,
                "a manifest that names a `role` carries no recipe of its own; \
                 remove `[image]`, or remove `role` and keep the recipe"
            ),
            ManifestError::Version(found) => {
                write!(
                    f,
                    "this wormhole reads manifest version {VERSION}, not {found}"
                )
            }
            ManifestError::Sha256NotHex(value) => write!(
                f,
                "a sha256 must be 64 lowercase hex characters, not {value}"
            ),
            ManifestError::ArtifactPath(into) => write!(
                f,
                "[[image.artifact]] into must name a file under {scratch}, \
                 the build box's throwaway directory — not {into}",
                scratch = crate::mount_plan::BUILD_SCRATCH
            ),
            ManifestError::ArtifactWithNoBuild(url) => write!(
                f,
                "[[image.artifact]] {url} is fetched for a recipe with no `build` line \
                 at all, so nothing could read it and the image would be the same without it"
            ),
            ManifestError::PackageSource(source) => write!(
                f,
                "package source {source} has no `$repo`, so pacman would fetch every \
                 repository from one address; wormhole builds Arch Linux, and a source \
                 reads like https://archive.archlinux.org/repos/2026/11/25/$repo/os/$arch"
            ),
            ManifestError::CacheWithoutSource(cache) => write!(
                f,
                "package cache {cache} has no package_sources beside it, and pacman \
                 asks a cache only for packages, never for the list of them"
            ),
            ManifestError::UnknownProduct(name) => write!(
                f,
                "unknown agent {name}; wormhole knows {}",
                product::names().collect::<Vec<_>>().join(", ")
            ),
            ManifestError::DuplicateProduct(name) => {
                write!(f, "run names {name} twice")
            }
            ManifestError::ModelOnManyRuns => write!(
                f,
                "[agent] model needs a single run; a list of products has no one place to put it"
            ),
            ManifestError::ProductNotInRole { wanted, offered } if offered.is_empty() => {
                write!(
                    f,
                    "this role runs no agent, so --run {wanted} has nothing to pick"
                )
            }
            ManifestError::ProductNotInRole { wanted, offered } => write!(
                f,
                "this role does not run {wanted}; it runs {}",
                offered.join(", ")
            ),
            ManifestError::EnvAskConflict(name) => write!(
                f,
                "[env.{name}] has a value already, so `ask` could never \
                 act; drop it or drop `fixed`/`default`"
            ),
            ManifestError::EnvBoxOwn(name) => {
                write!(f, "[env.{name}]: {}", crate::spec::box_own_refusal(name))
            }
            ManifestError::EnvFixedConflict(name) => write!(
                f,
                "[env.{name}] is fixed, so `default` could never act; \
                 drop one of them"
            ),
            ManifestError::NoProduct => write!(f, "no agent named, so there is nothing to run"),
            ManifestError::SshHosts(hosts) if hosts.is_empty() => write!(
                f,
                "[access.ssh] names no host, and a key lent for no host is lent for all; \
                 name each server the box may sign in to, like hosts = [\"github.com\"]"
            ),
            ManifestError::SshHosts(hosts) => write!(
                f,
                "[access.ssh] hosts takes bare host names, like github.com, not {}",
                hosts
                    .iter()
                    .map(|host| format!("\"{host}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl std::error::Error for ManifestError {}

fn table(text: &str) -> Result<toml::Table, ManifestError> {
    toml::from_str(text).map_err(|e| ManifestError::Syntax(e.message().to_owned()))
}

/// As the file wrote it: `1`, `"v1alpha1"`. Read before the body, so a file
/// from another version is named as such, not failed on a renamed key.
fn claimed_version(table: &toml::Table) -> Option<String> {
    table.get("version").map(|found| found.to_string())
}

/// The role a workspace's manifest hands its box to, if any. Not inheritance:
/// a manifest holding both `role` and `[image]` is refused, never merged.
pub fn names_a_role(text: &str) -> Result<Option<String>, ManifestError> {
    role_in(&table(text)?)
}

fn role_in(table: &toml::Table) -> Result<Option<String>, ManifestError> {
    let Some(role) = table.get("role") else {
        return Ok(None);
    };
    let role = role
        .as_str()
        .ok_or_else(|| ManifestError::Syntax("`role` must be a string".to_owned()))?;
    if table.contains_key("image") {
        return Err(ManifestError::RoleAndImage);
    }
    if role.trim().is_empty() {
        return Err(ManifestError::Syntax(
            "`role` names no role; give it a directory, a name, or a pinned ref".to_owned(),
        ));
    }
    Ok(Some(role.to_owned()))
}

pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let table = table(text)?;
    match claimed_version(&table) {
        Some(found) if found == VERSION.to_string() => {}
        Some(found) => return Err(ManifestError::Version(found)),
        None => return Err(ManifestError::Version("nothing".to_owned())),
    }
    // Said in this project's words rather than serde's `unknown field`.
    if role_in(&table)?.is_some() {
        return Err(ManifestError::HandsToARole);
    }
    let manifest: Manifest = table
        .try_into()
        .map_err(|e: toml::de::Error| ManifestError::Syntax(e.message().to_owned()))?;
    if !crate::is_lowercase_hex(&manifest.image.base_sha256, SHA256_HEX) {
        return Err(ManifestError::Sha256NotHex(manifest.image.base_sha256));
    }
    let mut destinations = std::collections::BTreeSet::new();
    for artifact in &manifest.image.artifacts {
        if !crate::is_lowercase_hex(&artifact.sha256, SHA256_HEX) {
            return Err(ManifestError::Sha256NotHex(artifact.sha256.clone()));
        }
        // Two artifacts at one destination is one bind over another: the
        // second wins and the first is fetched and never read.
        if !crate::mount_plan::is_in_build_scratch(&artifact.into)
            || !destinations.insert(&artifact.into)
        {
            return Err(ManifestError::ArtifactPath(artifact.into.clone()));
        }
    }
    if let Some(source) = manifest
        .image
        .package_sources
        .iter()
        .chain(&manifest.image.package_caches)
        .find(|source| !source.contains("$repo"))
    {
        return Err(ManifestError::PackageSource(source.clone()));
    }
    if manifest.image.package_sources.is_empty()
        && let Some(cache) = manifest.image.package_caches.first()
    {
        return Err(ManifestError::CacheWithoutSource(cache.clone()));
    }
    if manifest.image.build.is_empty()
        && let Some(first) = manifest.image.artifacts.first()
    {
        return Err(ManifestError::ArtifactWithNoBuild(first.url.clone()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for name in &manifest.agent.run {
        product::known(name)?;
        if !seen.insert(name) {
            return Err(ManifestError::DuplicateProduct(name.clone()));
        }
    }
    if let Some(ssh) = &manifest.access.ssh {
        let bad: Vec<String> = ssh
            .hosts
            .iter()
            .filter(|host| !crate::ssh::is_plain_host(host))
            .cloned()
            .collect();
        if ssh.hosts.is_empty() || !bad.is_empty() {
            return Err(ManifestError::SshHosts(bad));
        }
    }
    if manifest.agent.run.len() > 1 && manifest.agent.model.is_some() {
        return Err(ManifestError::ModelOnManyRuns);
    }
    for (name, var) in &manifest.env {
        if var.fixed.is_some() && !var.default.is_empty() {
            return Err(ManifestError::EnvFixedConflict(name.clone()));
        }
        if crate::spec::BOX_OWN_ENV.contains(&name.as_str()) {
            return Err(ManifestError::EnvBoxOwn(name.clone()));
        }
        if var.ask && (var.fixed.is_some() || !var.default.is_empty()) {
            return Err(ManifestError::EnvAskConflict(name.clone()));
        }
    }
    Ok(manifest)
}

/// `[env]` as written, plus what the recipe implies: the terminal as defaults;
/// the model, the bound product and the CA pointers as fixed. The one input
/// every env screen and every resolution starts from.
#[must_use]
pub fn declarations(manifest: &Manifest, product: Option<&Product>) -> BTreeMap<String, EnvVar> {
    let fixed = |value: String| EnvVar {
        fixed: Some(value),
        ..EnvVar::default()
    };
    let mut declared = manifest.env.clone();
    for (name, default) in crate::terminfo::ENV_DEFAULTS {
        declared.entry(name.to_owned()).or_insert_with(|| EnvVar {
            default: default.to_owned(),
            ..EnvVar::default()
        });
    }
    if let Some(product) = product {
        // Only where the product reads a model variable: ANTHROPIC_MODEL exported
        // to codex would be read by nobody.
        if let (Some(model), Some(var)) = (manifest.agent.model.as_deref(), product.model_env) {
            declared.insert(var.to_owned(), fixed(model.to_owned()));
        }
        declared.insert(RUN_ENV.to_owned(), fixed(product.name.to_owned()));
        for (name, value) in product.env {
            declared
                .entry((*name).to_owned())
                .or_insert_with(|| fixed((*value).to_owned()));
        }
    }
    // A manifest that declares one of these names wins.
    if manifest.access.host_ca {
        for (name, bundle) in crate::ca::readers_pointing_at(crate::ca::CA_BUNDLE_IN_BOX) {
            declared
                .entry(name.to_owned())
                .or_insert_with(|| fixed(bundle));
        }
    }
    if manifest.access.ssh.is_some() {
        declared
            .entry(crate::ssh::AUTH_SOCK.to_owned())
            .or_insert_with(|| fixed(crate::ssh::AGENT_IN_BOX.to_owned()));
    }
    declared
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// `extra` goes above `[image]`, where TOML requires a top-level key to be.
    fn text(extra: &str) -> String {
        format!(
            "version = {VERSION}\n{extra}[image]\nbase = \"https://example.test/rootfs.tar.gz\"\nbase_sha256 = \"{DIGEST}\"\n"
        )
    }

    fn minimal() -> String {
        text("")
    }

    fn full(extra: &str) -> Manifest {
        parse(&text(extra)).expect("valid")
    }

    /// `extra` goes after the `[image]` header: `build` lines and
    /// `[[image.artifact]]` tables belong to that table.
    fn image(extra: &str) -> String {
        format!("{}{extra}", text(""))
    }

    /// `declarations` resolved as a bare start would: no `--run`, no `--env`.
    fn box_env(manifest: &Manifest, host: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let product = product::bind(manifest, None).expect("offered");
        crate::boxenv::to_env(&crate::boxenv::resolve(
            &declarations(manifest, product),
            &[],
            host,
            &BTreeMap::new(),
        ))
    }

    fn host(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn a_version_and_a_base_are_enough_and_hand_the_box_nothing() {
        let manifest = parse(&minimal()).expect("valid");
        assert!(manifest.image.packages.is_empty());
        assert!(manifest.agent.run.is_empty());
        assert_eq!(manifest.agent.preflight, None);
        assert_eq!(manifest.agent.resume, Resume::Here);
        assert!(manifest.access.grants.is_empty());
        assert_eq!(manifest.access.dns, None);
        assert_eq!(manifest.access.credentials, Credentials::None);
        assert!(!manifest.access.host_ca);
        assert_eq!(manifest.access.network, Network::Own);
        assert!(manifest.env.is_empty());
    }

    #[test]
    fn a_box_gets_its_own_network_unless_the_manifest_says_host() {
        assert_eq!(
            full("[access]\nnetwork = \"host\"\n").access.network,
            Network::Host
        );
        assert!(parse(&text("[access]\nnetwork = \"lan\"\n")).is_err());
    }

    #[test]
    fn a_manifest_not_of_this_version_is_refused_by_what_it_claims() {
        for (case, text, claimed) in [
            (
                "another version, refused not guessed at",
                minimal().replace(
                    &format!("version = {VERSION}"),
                    &format!("version = {}", VERSION + 1),
                ),
                (VERSION + 1).to_string(),
            ),
            (
                "from before the keys were renamed, named as old",
                "version = \"v1alpha1\"\nrootfs = \"https://x.test/r.tar.gz\"\n".to_owned(),
                "\"v1alpha1\"".to_owned(),
            ),
            (
                "no version at all",
                minimal().replace(&format!("version = {VERSION}\n"), ""),
                "nothing".to_owned(),
            ),
        ] {
            let err = parse(&text).expect_err(case);
            assert_eq!(err, ManifestError::Version(claimed), "{case}");
            assert!(
                err.to_string().contains(&format!("version {VERSION}")),
                "{case}: {err}"
            );
        }
    }

    #[test]
    fn an_unknown_field_is_refused_rather_than_ignored() {
        let err = parse(&format!("{}packagez = [\"git\"]\n", minimal())).unwrap_err();
        assert!(
            matches!(err, ManifestError::Syntax(ref d) if d.contains("packagez")),
            "{err}"
        );
    }

    #[test]
    fn a_digest_that_is_not_64_lowercase_hex_is_refused() {
        for (case, text, digest) in [
            (
                "a short base digest",
                minimal().replace(DIGEST, "abc123"),
                "abc123".to_owned(),
            ),
            (
                "an uppercase base digest, refused so comparisons stay simple",
                minimal().replace(DIGEST, &DIGEST.to_uppercase()),
                DIGEST.to_uppercase(),
            ),
            (
                "an artifact digest, held to the rule the base is",
                image(
                    "build = [\"true\"]\n[[image.artifact]]\nurl = \"https://x.test/f\"\n\
                     sha256 = \"nothex\"\ninto = \"/tmp/f\"\n",
                ),
                "nothex".to_owned(),
            ),
        ] {
            assert_eq!(
                parse(&text),
                Err(ManifestError::Sha256NotHex(digest)),
                "{case}"
            );
        }
    }

    #[test]
    fn an_agent_run_wormhole_cannot_honour_is_refused() {
        for (case, extra, refusal) in [
            (
                "a product wormhole cannot launch, refused at parse time",
                "[agent]\nrun = \"telepathy\"\n",
                ManifestError::UnknownProduct("telepathy".to_owned()),
            ),
            (
                "an empty list, not read as no product",
                "[agent]\nrun = []\n",
                ManifestError::Syntax(
                    "run must name at least one agent; omit the key for none".to_owned(),
                ),
            ),
            (
                "a list with a duplicate",
                "[agent]\nrun = [\"claude\", \"claude\"]\n",
                ManifestError::DuplicateProduct("claude".to_owned()),
            ),
            (
                "a list carrying a model",
                "[agent]\nrun = [\"claude\", \"grok\"]\nmodel = \"claude-fable-5\"\n",
                ManifestError::ModelOnManyRuns,
            ),
        ] {
            assert_eq!(parse(&text(extra)), Err(refusal), "{case}");
        }
    }

    #[test]
    fn a_credentials_mode_prints_as_a_manifest_spells_it() {
        for spelled in ["none", "copy", "share"] {
            let manifest = full(&format!("[access]\ncredentials = \"{spelled}\"\n"));
            assert_eq!(manifest.access.credentials.to_string(), spelled);
        }
    }

    #[test]
    fn every_box_is_told_a_terminal_without_the_manifest_saying_so() {
        let bare = full("");
        assert_eq!(
            box_env(&bare, &host(&[])).get("TERM").map(String::as_str),
            Some("xterm-256color")
        );
        let told = box_env(
            &bare,
            &host(&[("TERM", "xterm-ghostty"), ("COLORTERM", "truecolor")]),
        );
        assert_eq!(told.get("TERM").map(String::as_str), Some("xterm-ghostty"));
        assert_eq!(told.get("COLORTERM").map(String::as_str), Some("truecolor"));
        assert_eq!(told.get("TERM_PROGRAM").map(String::as_str), Some(""));
        let own = full("[env.TERM]\nfixed = \"vt100\"\n");
        assert_eq!(
            box_env(&own, &host(&[("TERM", "xterm-ghostty")]))
                .get("TERM")
                .map(String::as_str),
            Some("vt100")
        );
    }

    #[test]
    fn a_name_the_box_sets_for_itself_cannot_be_declared() {
        for name in crate::spec::BOX_OWN_ENV {
            assert_eq!(
                parse(&text(&format!("[env.{name}]\nfixed = \"x\"\n"))),
                Err(ManifestError::EnvBoxOwn(name.to_owned())),
            );
        }
    }

    #[test]
    fn an_env_value_that_could_never_act_is_refused() {
        for (case, extra, refusal) in [
            (
                "a fixed variable takes no default",
                "[env.SHELL]\nfixed = \"/bin/bash\"\ndefault = \"/bin/sh\"\n",
                ManifestError::EnvFixedConflict("SHELL".to_owned()),
            ),
            (
                "an asked variable takes no fixed",
                "[env.KEY]\nask = true\nfixed = \"x\"\n",
                ManifestError::EnvAskConflict("KEY".to_owned()),
            ),
            (
                "an asked variable takes no default",
                "[env.KEY]\nask = true\ndefault = \"x\"\n",
                ManifestError::EnvAskConflict("KEY".to_owned()),
            ),
        ] {
            assert_eq!(parse(&text(extra)), Err(refusal), "{case}");
        }
    }

    #[test]
    fn an_undeclared_host_variable_never_reaches_the_box() {
        let env = box_env(&full(""), &host(&[("AWS_SECRET_ACCESS_KEY", "leak")]));
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"), "{env:?}");
    }

    #[test]
    fn an_artifact_lands_in_the_build_scratch_or_nowhere() {
        for bad in ["tmp/f", "/tmp/../etc/passwd", "/", "/opt/f", "/tmp"] {
            let text = image(&format!(
                "build = [\"true\"]\n[[image.artifact]]\nurl = \"https://x.test/f\"\n\
                 sha256 = \"{DIGEST}\"\ninto = \"{bad}\"\n"
            ));
            assert!(
                matches!(parse(&text), Err(ManifestError::ArtifactPath(_))),
                "{bad} was accepted"
            );
        }
    }

    #[test]
    fn a_package_source_leaves_the_repository_to_pacman() {
        let alpine =
            image("package_sources = [\"http://dl-cdn.alpinelinux.org/alpine/v3.22/main\"]\n");
        assert!(matches!(
            parse(&alpine),
            Err(ManifestError::PackageSource(_))
        ));
        let arch = image(
            "package_sources = [\"https://archive.archlinux.org/repos/2026/11/25/$repo/os/$arch\"]\n",
        );
        assert!(parse(&arch).is_ok());
    }

    #[test]
    fn a_package_cache_leaves_the_repository_to_pacman_and_needs_a_source() {
        let fixed =
            image("package_caches = [\"https://geo.mirror.pkgbuild.com/extra/os/x86_64\"]\n");
        assert!(matches!(
            parse(&fixed),
            Err(ManifestError::PackageSource(_))
        ));
        let cache = "https://geo.mirror.pkgbuild.com/$repo/os/$arch";
        let alone = image(&format!("package_caches = [\"{cache}\"]\n"));
        assert!(matches!(
            parse(&alone),
            Err(ManifestError::CacheWithoutSource(_))
        ));
        let named = image(&format!(
            "package_sources = [\"https://a.test/$repo\"]\npackage_caches = [\"{cache}\"]\n"
        ));
        assert_eq!(parse(&named).expect("valid").image.package_caches, [cache]);
    }

    #[test]
    fn an_artifact_in_a_recipe_that_runs_nothing_is_refused() {
        let artifact =
            format!("[[image.artifact]]\nurl = \"u\"\nsha256 = \"{DIGEST}\"\ninto = \"/tmp/f\"\n");
        assert!(matches!(
            parse(&image(&artifact)),
            Err(ManifestError::ArtifactWithNoBuild(_))
        ));
        assert!(parse(&image(&format!("build = [\"true\"]\n{artifact}"))).is_ok());
    }

    #[test]
    fn two_artifacts_may_not_land_on_one_path() {
        let both = format!(
            "build = [\"true\"]\n\
             [[image.artifact]]\nurl = \"one\"\nsha256 = \"{DIGEST}\"\ninto = \"/tmp/f\"\n\
             [[image.artifact]]\nurl = \"two\"\nsha256 = \"{DIGEST}\"\ninto = \"/tmp/f\"\n"
        );
        assert!(matches!(
            parse(&image(&both)),
            Err(ManifestError::ArtifactPath(_))
        ));
    }

    #[test]
    fn host_ca_alone_decides_whether_clients_are_pointed_at_the_bundle() {
        for (case, extra, bundle) in [
            (
                "trusting the host CA points every client at the bundle",
                "[access]\nhost_ca = true\n",
                Some(crate::ca::CA_BUNDLE_IN_BOX),
            ),
            ("no host CA names no bundle", "", None),
        ] {
            let env = box_env(&full(extra), &BTreeMap::new());
            for name in crate::ca::READERS {
                assert_eq!(env.get(name).map(String::as_str), bundle, "{case}: {name}");
            }
        }
    }

    #[test]
    fn a_declared_bundle_beats_the_one_host_ca_implies() {
        let manifest = full(
            "[access]\nhost_ca = true\n\
             [env.NODE_EXTRA_CA_CERTS]\nfixed = \"/etc/mine.pem\"\n",
        );
        let env = box_env(&manifest, &BTreeMap::new());
        assert_eq!(
            env.get("NODE_EXTRA_CA_CERTS").map(String::as_str),
            Some("/etc/mine.pem")
        );
        // The rest still get the mounted bundle.
        assert_eq!(
            env.get("GIT_SSL_CAINFO").map(String::as_str),
            Some(crate::ca::CA_BUNDLE_IN_BOX)
        );
    }

    #[test]
    fn names_a_role_reads_the_role_or_refuses_what_it_cannot_use() {
        let pinned = "github:you/java@1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e";
        let names_nothing = ManifestError::Syntax(
            "`role` names no role; give it a directory, a name, or a pinned ref".to_owned(),
        );
        for (case, manifest, read) in [
            (
                "a workspace hands its box to a role",
                format!("version = 1\nrole = \"{pinned}\"\n"),
                Ok(Some(pinned.to_owned())),
            ),
            (
                "a manifest with a recipe names no role",
                minimal(),
                Ok(None),
            ),
            (
                "naming a role and carrying a recipe",
                text("role = \"alphaca\"\n"),
                Err(ManifestError::RoleAndImage),
            ),
            (
                "an empty role",
                "version = 1\nrole = \"\"\n".to_owned(),
                Err(names_nothing.clone()),
            ),
            (
                "a blank role",
                "version = 1\nrole = \"   \"\n".to_owned(),
                Err(names_nothing),
            ),
        ] {
            assert_eq!(names_a_role(&manifest), read, "{case}");
        }
    }

    #[test]
    fn a_manifest_that_hands_over_is_refused_where_a_recipe_was_wanted() {
        let refused = parse("version = 1\nrole = \"alphaca\"\n").expect_err("no recipe");
        assert_eq!(refused, ManifestError::HandsToARole);
        let said = refused.to_string();
        assert!(said.contains("role"), "{said}");
        assert!(!said.contains("unknown field"), "{said}");
    }

    #[test]
    fn a_manifest_takes_back_a_setting_by_declaring_it() {
        let env = box_env(
            &full(
                "[agent]\nrun = \"claude\"\n[env.CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK]\nfixed = \"\"\n",
            ),
            &host(&[]),
        );
        assert_eq!(
            env.get("CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK")
                .map(String::as_str),
            Some("")
        );
    }

    #[test]
    fn the_bound_product_is_a_fixed_variable_the_preflight_can_read() {
        let manifest = full("[agent]\nrun = [\"claude\", \"grok\"]\n");
        let product = product::bind(&manifest, Some("grok")).expect("offered");
        let declared = declarations(&manifest, product);
        assert_eq!(declared[RUN_ENV].fixed.as_deref(), Some("grok"));
        assert!(!declarations(&full(""), None).contains_key(RUN_ENV));
    }

    /// A manifest that runs `name` alone, with `rest` in its `[agent]`.
    fn running(name: &str, rest: &str) -> Manifest {
        full(&format!("[agent]\nrun = \"{name}\"\n{rest}"))
    }

    #[test]
    fn a_model_reaches_a_product_only_through_the_variable_it_reads() {
        for name in product::names() {
            let reads = product::named(name).expect("in the table").model_env;
            let env = box_env(&running(name, "model = \"some-model\"\n"), &host(&[]));
            let carriers: Vec<&str> = env
                .iter()
                .filter(|(_, value)| *value == "some-model")
                .map(|(variable, _)| variable.as_str())
                .collect();
            assert_eq!(carriers, reads.into_iter().collect::<Vec<_>>(), "{name}");
        }
    }

    #[test]
    fn a_box_is_told_its_own_products_settings_and_no_others() {
        let settings = |name: &str| product::named(name).expect("in the table").env;
        for name in product::names() {
            let undone: Vec<(&str, &str)> = settings(name)
                .iter()
                .map(|(variable, _)| (*variable, "undone"))
                .collect();
            let env = box_env(&running(name, ""), &host(&undone));
            for (variable, value) in settings(name) {
                assert_eq!(
                    env.get(*variable).map(String::as_str),
                    Some(*value),
                    "{name} {variable}"
                );
            }
            for other in product::names().filter(|other| *other != name) {
                for (variable, _) in settings(other) {
                    assert!(
                        !env.contains_key(*variable),
                        "a {name} box carries {other}'s {variable}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_ssh_key_is_lent_for_the_hosts_the_role_names() {
        let manifest = full(
            "[access.ssh]\nkey = \"~/.ssh/id_ed25519\"\nhosts = [\"github.com\", \"gitlab.example.com\"]\n",
        );
        assert_eq!(
            manifest.access.ssh,
            Some(Ssh {
                key: Some("~/.ssh/id_ed25519".to_owned()),
                hosts: vec!["github.com".to_owned(), "gitlab.example.com".to_owned()],
            })
        );
        let without_key =
            full("[access.ssh]\nhosts = [\"github.com\", \"[185.114.48.232]:2222\"]\n");
        assert_eq!(
            without_key.access.ssh,
            Some(Ssh {
                key: None,
                hosts: vec!["github.com".to_owned(), "[185.114.48.232]:2222".to_owned()],
            })
        );
        assert_eq!(full("").access.ssh, None);
    }

    #[test]
    fn an_ssh_key_for_no_host_or_for_more_than_a_host_is_refused() {
        for (case, hosts) in [
            ("no host at all would lend the key everywhere", "[]"),
            ("an option, not a host", "[\"-oProxyCommand=x\"]"),
            ("a user rides along", "[\"git@github.com\"]"),
            ("a hop chain", "[\"jump>github.com\"]"),
            ("a space", "[\"github.com x\"]"),
            ("a zero port", "[\"[github.com]:0\"]"),
            ("empty", "[\"\"]"),
        ] {
            let text = text(&format!(
                "[access.ssh]\nkey = \"~/.ssh/id\"\nhosts = {hosts}\n"
            ));
            assert!(
                matches!(parse(&text), Err(ManifestError::SshHosts(_))),
                "{case}"
            );
        }
    }

    #[test]
    fn a_lent_ssh_key_points_the_box_at_its_agent() {
        let with = full("[access.ssh]\nkey = \"~/.ssh/id\"\nhosts = [\"github.com\"]\n");
        let env = box_env(&with, &BTreeMap::new());
        assert_eq!(
            env.get(crate::ssh::AUTH_SOCK).map(String::as_str),
            Some(crate::ssh::AGENT_IN_BOX)
        );
        // The host's own agent never reaches a box that was lent no key.
        let host = host(&[(crate::ssh::AUTH_SOCK, "/run/user/1000/agent")]);
        assert!(!box_env(&full(""), &host).contains_key(crate::ssh::AUTH_SOCK));
    }
}
