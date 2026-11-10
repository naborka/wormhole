//! The box recipe, as written in `wormhole.toml`: which base to start
//! from, what to install into it, which product runs, and what it may see.
//! Parsing, validation and the decisions that follow from it — fetching,
//! installing and launching live in the `wormhole` binary.
//!
//! Only `version` and `name` sit at the top level; everything else is in
//! a named table. TOML reads a top-level key written below a header as
//! part of that header's table, so no two tables share a key spelling —
//! a misplaced line lands on a field that does not exist and is refused
//! by name, rather than quietly meaning something else.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use crate::product::{self, Product};

/// The only manifest version this build understands. A manifest names it
/// so a newer one is refused clearly instead of half-read.
pub const VERSION: u32 = 1;

/// A SHA-256 written out: 64 lowercase hex characters. The base and every
/// artifact are held to it.
const SHA256_HEX: usize = 64;

/// A box recipe.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    /// What the box calls itself in `wormhole ps` and the panel. Nothing
    /// functional hangs off it.
    #[serde(default)]
    pub name: Option<String>,
    pub image: Image,
    #[serde(default)]
    pub agent: Agent,
    #[serde(default)]
    pub access: Access,
    #[serde(default)]
    pub runtime: Runtime,
    /// What the box may use of the machine.
    #[serde(default)]
    pub limits: crate::limits::Limits,
    /// The box's whole environment, declared. Nothing else reaches it.
    #[serde(default)]
    pub env: BTreeMap<String, EnvVar>,
}

/// What gets built, and nothing else. The digest of this table alone names
/// the image, so changing anything here rebuilds and changing anything
/// outside it never does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// Where the base rootfs tarball comes from.
    pub base: String,
    /// The tarball's SHA-256, lowercase hex. The build refuses anything else.
    pub base_sha256: String,
    /// Replaces `/etc/apk/repositories` before anything is installed. A
    /// minirootfs ships none that is usable, so packages need this.
    #[serde(default)]
    pub package_sources: Vec<String>,
    /// Packages for `apk add`, installed once when the image is built.
    #[serde(default)]
    pub packages: Vec<String>,
    /// Shell lines run inside the image after the packages, in order.
    #[serde(default)]
    pub build: Vec<String>,
    /// Files fetched on the host, proved by digest, and placed in the
    /// build box read-only. Written `[[image.artifact]]`, one table per
    /// file; the field is plural because a list of them is what it is.
    #[serde(default, rename = "artifact")]
    pub artifacts: Vec<Artifact>,
}

/// One file a build needs, named by URL and proved by its SHA-256.
///
/// The rule the base rootfs already lives by, applied to everything else a
/// recipe installs. Wormhole fetches it on the host, where the machine's
/// own resolver, proxy and trust store already work, checks the digest,
/// and binds it into the build box read-only. The box opens no connection
/// for it, so nothing about the transport has to be trusted and a network
/// that intercepts TLS cannot break the build.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Where the bytes come from. Any scheme `curl` speaks.
    pub url: String,
    /// Their SHA-256, lowercase hex. A mismatch stops the build.
    pub sha256: String,
    /// Where the file appears in the build box. Under
    /// [`crate::mount_plan::BUILD_SCRATCH`], which is a tmpfs, so the
    /// finished image carries what the artifact did and not the artifact.
    pub into: String,
}

/// Who runs in the box and what it reads before it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    /// Products this role may run. A string or a list of known names.
    /// Empty means a box that runs none. A list is a choice at start:
    /// `--run` names one, a terminal picks, a kept box keeps its own.
    /// Not `name`: the box has one of those, and two keys spelled alike in
    /// adjacent tables is how a misplaced line becomes a valid one.
    #[serde(default, deserialize_with = "deserialize_run")]
    pub run: Vec<String>,
    /// Passed to the product as its model, when it takes one.
    #[serde(default)]
    pub model: Option<String>,
    /// A file beside the manifest with extra instructions, appended after
    /// the built-in ones so it wins where they disagree.
    #[serde(default)]
    pub instructions: Option<String>,
    /// A script beside the manifest, run in the box before the agent
    /// starts. Where skills or extra tooling get set up. Seeded into the
    /// box home and run from there, because the manifest's directory — a
    /// role's especially — is not in the box.
    #[serde(default)]
    pub preflight: Option<String>,
    /// A directory beside the manifest whose files the agent reads on
    /// demand, not at start: the instructions name each one and when it
    /// applies, so a box pays for a rule set only when its subject comes
    /// up. Seeded into `rules/` at the box home, fresh on every start.
    #[serde(default)]
    pub rules: Option<String>,
    /// Whether a bare start in a workspace this role's boxes never ran in
    /// resumes one of them. One home then keeps its login and its setup
    /// for every workspace, and puts every project's history in reach of
    /// every other.
    #[serde(default)]
    pub resume: Resume,
}

/// How far a bare start looks for a box of this role to resume.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resume {
    /// Only boxes that already ran in this workspace.
    #[default]
    Here,
    /// Any box of this role, wherever it last ran.
    Anywhere,
}

/// A string is one product; a list is the products this role may run.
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

/// What the box can reach. Every field defaults to the answer that keeps
/// an agent working; each is one line away from the tighter one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    /// Host paths the box may see, as written — `~` allowed, expanded by
    /// the caller because a home directory is not a pure decision.
    #[serde(default)]
    pub grants: Vec<String>,
    /// The one resolver the box uses, build and run alike. Absent means
    /// the host's own `/etc/resolv.conf`, bound read-only — the box is on
    /// the host's network, so the host's resolver is the natural one.
    #[serde(default)]
    pub dns: Option<IpAddr>,
    /// How the agent gets a login. `"none"` (the default) starts with a
    /// clean box home and the agent's own `/login` does the rest;
    /// `"copy"` seeds the host's credential into the box home once, and
    /// the box refreshes its own copy from then on; `"share"` binds the
    /// host's credential file read-write, so a refresh in the box lands on
    /// the host too. A start typed with `--credentials` beats this.
    #[serde(default)]
    pub credentials: Credentials,
    /// Adds the host's CA bundle to the box's own trust, for networks that
    /// intercept TLS with their own CA — Cloudflare WARP, a corporate
    /// proxy. Adds, not replaces: OpenSSL reads `SSL_CERT_DIR` as well as
    /// the bundle and trusts the union, so the image's own roots keep
    /// working. The host path is found at start, not written here, so a
    /// role stays host-independent.
    ///
    /// It reaches the build box too. A recipe cannot pin what `npm` or
    /// `apk` resolve for themselves, so a build terminates some TLS of its
    /// own; everything a recipe *can* pin belongs in
    /// `[[image.artifact]]`, which needs no trust at all.
    #[serde(default)]
    pub host_ca: bool,
}

/// Where a box's agent login comes from.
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

/// How the box is made from its image and what it leaves behind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    /// `"copy"` (the default) or `"readonly"`. `"readonly"` binds the
    /// cached image itself instead of copying it, with a tmpfs seeded from
    /// the image over `/etc` and `/var`. A box then starts in the time it
    /// takes to mount rather than the time it takes to copy a gigabyte —
    /// and cannot install a package at run time, which is the trade.
    #[serde(default)]
    pub rootfs: crate::run::RootMode,
}

/// Where the preflight hook is seeded, relative to the box home. The
/// launcher writes it there; the launch command runs it from there.
pub const PREFLIGHT_SEED: &str = ".wormhole/preflight";

/// Where `[agent] rules` files are seeded, relative to the box home. Not
/// a dotfile: the agent is told to read them, so they sit where a `~/`
/// path in its instructions reaches without a hidden hop.
pub const RULES_SEED: &str = "rules";

/// The product this start bound, so a preflight hook can branch without
/// wormhole parsing it. Injected as a fixed env variable.
pub const RUN_ENV: &str = "WORMHOLE_RUN";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvVar {
    /// Used when the host has no value for it. An empty default means
    /// "declared, may be empty" — the host can fill it in.
    #[serde(default)]
    pub default: String,
    /// The host's value is ignored. For anything that describes the box
    /// rather than you — `SHELL` is a path inside the box, and your
    /// `/usr/bin/zsh` does not exist in here.
    #[serde(default)]
    pub fixed: Option<String>,
    /// With no value anywhere, a start on a terminal asks for one, once,
    /// and keeps the answer host-side for every box. A credential by
    /// nature, so it is masked wherever wormhole prints it.
    #[serde(default)]
    pub ask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    Syntax(String),
    Version(String),
    Sha256NotHex(String),
    /// An artifact destination that is not an absolute path inside the box.
    ArtifactPath(String),
    /// An artifact in a recipe with no build line at all.
    ArtifactWithNoBuild(String),
    UnknownProduct(String),
    /// `run` names the same product twice.
    DuplicateProduct(String),
    /// `model` with more than one `run` name: no one product to give it to.
    ModelOnManyRuns,
    /// `--run` named a known product this role does not offer.
    ProductNotInRole {
        wanted: String,
        offered: Vec<String>,
    },
    /// A fixed variable that also carries `default`.
    EnvFixedConflict(String),
    /// `ask` beside a value that is never missing.
    EnvAskConflict(String),
    /// A variable wormhole sets for every box.
    EnvBoxOwn(String),
    NoProduct,
    /// A manifest that both names a role and carries a recipe.
    RoleAndImage,
    /// A recipe was wanted and this manifest hands its box to a role.
    HandsToARole,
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
        }
    }
}

impl std::error::Error for ManifestError {}

/// The file as TOML, before anything is asked of it. Parsed once; the
/// version, the role and the removed keys are read off this table and
/// the manifest is built from it.
fn table(text: &str) -> Result<toml::Table, ManifestError> {
    toml::from_str(text).map_err(|e| ManifestError::Syntax(e.message().to_owned()))
}

/// What a wormhole file claims as its version, written exactly as it wrote
/// it — `1`, `"v1alpha1"`, or `None` for a file that names none.
///
/// Read before the file itself, so one from another version is named as
/// such instead of surfacing as a type error on one field or a heap of
/// unknown keys. That is the whole reason the key exists.
fn claimed_version(table: &toml::Table) -> Option<String> {
    table.get("version").map(|found| found.to_string())
}

/// The role a workspace's manifest hands its box over to, if it does.
///
/// Read before the manifest is parsed, because a manifest that names a
/// role carries no recipe of its own — `[image]` is required and there
/// would be nothing to put in it. A project says which role it uses in one
/// line, everyone who clones it types `wormhole box` and nothing else, and
/// the pin moves in a pull request rather than in somebody's shell history.
///
/// Not inheritance. `role` names the recipe *instead of* carrying one; a
/// manifest holding both is refused rather than merged, because merging is
/// where a key like this turns into an override system nobody can predict.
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

/// The box's environment: every variable the manifest declares, taking the
/// host's value when it has one and the default when it does not. Anything
/// the manifest does not name never reaches the box.
///
/// Everything the manifest declares plus what the recipe implies — `[env]`
/// as written, with the model and the CA pointers folded in as fixed ones
/// and the terminal as defaults. The single input every env screen and
/// every resolution starts from.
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
        // Only where the product reads a model variable at all: exporting
        // ANTHROPIC_MODEL to codex would be a line nobody reads, and a lie
        // about how the model was passed.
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
    // Mounting the host's bundle is not enough on its own: the clients in
    // the box mostly do not read that path unless they are told to, and
    // the product's own runtime never reads the filesystem at all. Named as
    // defaults, so a manifest that declares one of these means it and wins.
    if manifest.access.host_ca {
        for (name, bundle) in crate::ca::readers_pointing_at(crate::ca::CA_BUNDLE_IN_BOX) {
            declared
                .entry(name.to_owned())
                .or_insert_with(|| fixed(bundle));
        }
    }
    declared
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// The smallest manifest that parses. `extra` goes above `[image]`,
    /// where TOML requires a top-level key to be.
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

    /// A manifest whose `[image]` carries `extra`. `build` lines and
    /// `[[image.artifact]]` tables belong to that table, so they go after
    /// its header, not above it where `text` puts things.
    fn image(extra: &str) -> String {
        format!("{}{extra}", text(""))
    }

    /// `declarations` resolved as a bare start would: no `--run`, no
    /// `--env`. What these tests pin is the fold above, not the resolver,
    /// which `boxenv` proves for itself.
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

    /// What a manifest does not say, the box does not get: no product, no
    /// grant, no login, no host trust, no home shared across workspaces.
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
        assert!(manifest.env.is_empty());
    }

    #[test]
    fn a_manifest_from_another_version_is_refused_not_guessed_at() {
        let text = minimal().replace(
            &format!("version = {VERSION}"),
            &format!("version = {}", VERSION + 1),
        );
        assert_eq!(
            parse(&text),
            Err(ManifestError::Version((VERSION + 1).to_string()))
        );
    }

    /// The version key earns its place on exactly this case: a file whose
    /// keys have been renamed since. It must say which version it is, not
    /// fail on the first key that moved.
    #[test]
    fn a_manifest_from_before_the_keys_were_renamed_is_named_as_old() {
        let text = "version = \"v1alpha1\"\nrootfs = \"https://x.test/r.tar.gz\"\n";
        let err = parse(text).unwrap_err();
        assert_eq!(err, ManifestError::Version("\"v1alpha1\"".to_owned()));
        assert!(err.to_string().contains("version 1"), "{err}");
    }

    #[test]
    fn a_manifest_that_names_no_version_is_refused() {
        let text = minimal().replace(&format!("version = {VERSION}\n"), "");
        assert_eq!(
            parse(&text),
            Err(ManifestError::Version("nothing".to_owned()))
        );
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
    fn a_short_digest_is_refused() {
        let text = minimal().replace(DIGEST, "abc123");
        assert_eq!(
            parse(&text),
            Err(ManifestError::Sha256NotHex("abc123".to_owned()))
        );
    }

    #[test]
    fn an_uppercase_digest_is_refused_so_comparisons_stay_simple() {
        let text = minimal().replace(DIGEST, &DIGEST.to_uppercase());
        assert!(matches!(parse(&text), Err(ManifestError::Sha256NotHex(_))));
    }

    #[test]
    fn a_product_wormhole_cannot_launch_is_refused_at_parse_time() {
        let text = format!("{}[agent]\nrun = \"telepathy\"\n", minimal());
        assert_eq!(
            parse(&text),
            Err(ManifestError::UnknownProduct("telepathy".to_owned()))
        );
    }

    /// `--credentials` and every message spell a mode the way a manifest
    /// does.
    #[test]
    fn a_credentials_mode_prints_as_a_manifest_spells_it() {
        for spelled in ["none", "copy", "share"] {
            let manifest = full(&format!("[access]\ncredentials = \"{spelled}\"\n"));
            assert_eq!(manifest.access.credentials.to_string(), spelled);
        }
    }

    /// The terminal is wormhole's business: it carries the description in,
    /// so it names the fallback too. A manifest that says otherwise wins.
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

    /// A fixed value already answers the question `default` asks, so a
    /// manifest combining them is confused, not flexible.
    #[test]
    fn a_fixed_variable_takes_no_default() {
        let extra = "[env.SHELL]\nfixed = \"/bin/bash\"\ndefault = \"/bin/sh\"\n";
        assert!(
            matches!(parse(&text(extra)), Err(ManifestError::EnvFixedConflict(_))),
            "{extra}"
        );
    }

    /// A value that is fixed or defaulted is never missing, so asking for
    /// it could never happen; a manifest combining them is confused.
    #[test]
    fn an_asked_variable_takes_no_fixed_and_no_default() {
        for extra in [
            "[env.KEY]\nask = true\nfixed = \"x\"\n",
            "[env.KEY]\nask = true\ndefault = \"x\"\n",
        ] {
            assert!(
                matches!(parse(&text(extra)), Err(ManifestError::EnvAskConflict(_))),
                "{extra}"
            );
        }
    }

    #[test]
    fn an_undeclared_host_variable_never_reaches_the_box() {
        let env = box_env(&full(""), &host(&[("AWS_SECRET_ACCESS_KEY", "leak")]));
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"), "{env:?}");
    }

    #[test]
    fn an_artifact_digest_is_held_to_the_rule_the_base_is() {
        let text = image(
            "build = [\"true\"]\n[[image.artifact]]\nurl = \"https://x.test/f\"\n\
             sha256 = \"nothex\"\ninto = \"/tmp/f\"\n",
        );
        assert!(matches!(parse(&text), Err(ManifestError::Sha256NotHex(_))));
    }

    /// An artifact is bound over the build box's root, which is the image
    /// being built. Anywhere but the scratch tmpfs would leave an empty
    /// file behind in the finished image once the mount goes — so the
    /// scratch is the only place one may land, and `..` is refused before
    /// the prefix is believed.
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

    /// The digest answers "what is in this image". An artifact no build
    /// line can reach changes nothing about that, so two byte-identical
    /// images would sit under two digests — the digest would be saying
    /// something untrue. Refused rather than fetched and ignored.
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

    /// Two artifacts at one destination is one bind over another: the
    /// second wins, the first is fetched and never read, and the recipe
    /// says something that is not true of the image it builds.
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

    /// The bug this pins: `host_ca = true` mounted the host's bundle and
    /// stopped. The agent is Node, Node carries its own roots and never
    /// reads a bundle off the filesystem, so on a network that intercepts
    /// TLS the one program wormhole exists to run still refused to connect.
    #[test]
    fn trusting_the_host_ca_points_every_client_at_the_bundle() {
        let env = box_env(&full("[access]\nhost_ca = true\n"), &BTreeMap::new());
        for name in crate::ca::READERS {
            assert_eq!(
                env.get(name).map(String::as_str),
                Some(crate::ca::CA_BUNDLE_IN_BOX),
                "{name}"
            );
        }
    }

    /// Off unless asked for. A box that was never told to trust the host
    /// must not be pointed at a bundle it does not have.
    #[test]
    fn no_host_ca_names_no_bundle() {
        let env = box_env(&full(""), &BTreeMap::new());
        for name in crate::ca::READERS {
            assert!(!env.contains_key(name), "{name}");
        }
    }

    /// A manifest that declares one of these names itself means it.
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

    /// A project either wrote out a whole recipe or everyone working on it
    /// typed `--role X` by hand, every time, correctly, forever. There was
    /// no third option; this is it.
    #[test]
    fn a_workspace_can_hand_its_box_to_a_role() {
        let sha = "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e";
        let text = format!("version = 1\nrole = \"github:you/java@{sha}\"\n");
        assert_eq!(
            names_a_role(&text),
            Ok(Some(format!("github:you/java@{sha}")))
        );
    }

    /// A role's own manifest naming a role would chain, and roles do not.
    /// The rule used to be enforced only by accident — `Manifest` has no
    /// `role` field, so serde said `unknown field` and named the key
    /// rather than the rule.
    #[test]
    fn a_manifest_that_hands_over_is_refused_where_a_recipe_was_wanted() {
        let refused = parse("version = 1\nrole = \"alphaca\"\n").expect_err("no recipe");
        assert_eq!(refused, ManifestError::HandsToARole);
        let said = refused.to_string();
        assert!(said.contains("role"), "{said}");
        assert!(!said.contains("unknown field"), "{said}");
    }

    /// A manifest that carries its own recipe hands over to nothing.
    #[test]
    fn a_manifest_with_a_recipe_names_no_role() {
        assert_eq!(names_a_role(&minimal()), Ok(None));
    }

    /// Not inheritance. Merging a role's recipe with a local one is where
    /// a key like this turns into an override system nobody can predict,
    /// so both together is refused rather than resolved.
    #[test]
    fn naming_a_role_and_carrying_a_recipe_is_refused() {
        let text = text("role = \"alphaca\"\n");
        assert_eq!(names_a_role(&text), Err(ManifestError::RoleAndImage));
    }

    /// An empty `role` is a line somebody meant to fill in. Said here,
    /// rather than resolved as a role with no name.
    #[test]
    fn a_role_that_names_nothing_is_refused() {
        for empty in ["", "   "] {
            let text = format!("version = 1\nrole = \"{empty}\"\n");
            assert!(names_a_role(&text).is_err(), "{empty:?}");
        }
    }

    /// A role that wants a flagged message to switch models after all
    /// says so in its own `[env]`.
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
    fn a_run_list_names_every_product_the_role_may_launch() {
        let manifest = full("[agent]\nrun = [\"claude\", \"codex\", \"grok\"]\n");
        assert_eq!(
            manifest.agent.run,
            vec!["claude".to_owned(), "codex".to_owned(), "grok".to_owned()]
        );
    }

    #[test]
    fn an_empty_run_list_is_refused_rather_than_read_as_no_product() {
        let err = parse(&text("[agent]\nrun = []\n")).unwrap_err();
        assert!(
            matches!(err, ManifestError::Syntax(ref d) if d.contains("at least one")),
            "{err}"
        );
    }

    #[test]
    fn a_run_list_with_a_duplicate_is_refused() {
        assert_eq!(
            parse(&text("[agent]\nrun = [\"claude\", \"claude\"]\n")),
            Err(ManifestError::DuplicateProduct("claude".to_owned()))
        );
    }

    #[test]
    fn a_run_list_cannot_carry_a_model() {
        assert_eq!(
            parse(&text(
                "[agent]\nrun = [\"claude\", \"grok\"]\nmodel = \"claude-fable-5\"\n"
            )),
            Err(ManifestError::ModelOnManyRuns)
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

    /// A product that reads no variable for a model gets it through its
    /// config file, and no variable says a model was passed that way.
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

    /// What the box settles for a product the host cannot undo, and no
    /// other product's box is told it.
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
}
