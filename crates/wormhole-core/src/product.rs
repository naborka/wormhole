//! The products a box can run, and everything wormhole knows about each
//! one: its command, where it reads its instructions, where its login
//! lives, and what a start writes into its own config.

use crate::manifest::{Credentials, Manifest, ManifestError, PREFLIGHT_SEED};

/// At the box home root. Each product's own path holds a pointer to it, so
/// the text exists once.
pub const INSTRUCTIONS_SEED: &str = "AGENTS.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// A file whose whole content is an import line the product follows.
    Import(&'static str),
    /// A symlink to the canonical file, for a product with no import syntax.
    Symlink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Written on every start, over whatever a past session left.
    Settled,
    /// Written only where the file has no value, so a later choice survives.
    Initial,
    /// Added to a list if absent, keeping existing members.
    Member,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
}

/// One segment of the table path to a key a start writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Name(&'static str),
    /// The box's workspace path: products keep per-directory answers under it.
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Literal {
    Bool(bool),
    Text(&'static str),
    Workspace,
}

#[derive(Debug)]
struct Answer {
    table: &'static [Key],
    key: &'static str,
    value: Literal,
    rule: Rule,
}

const fn settled(table: &'static [Key], key: &'static str, value: Literal) -> Answer {
    Answer {
        table,
        key,
        value,
        rule: Rule::Settled,
    }
}

const fn initial(table: &'static [Key], key: &'static str, value: Literal) -> Answer {
    Answer {
        table,
        key,
        value,
        rule: Rule::Initial,
    }
}

const fn member(table: &'static [Key], key: &'static str, value: Literal) -> Answer {
    Answer {
        table,
        key,
        value,
        rule: Rule::Member,
    }
}

impl Answer {
    fn resolve(&self, workspace: &str) -> Entry {
        Entry {
            table: self
                .table
                .iter()
                .map(|key| match key {
                    Key::Name(name) => (*name).to_owned(),
                    Key::Workspace => workspace.to_owned(),
                })
                .collect(),
            key: self.key.to_owned(),
            value: match self.value {
                Literal::Bool(value) => serde_json::Value::Bool(value),
                Literal::Text(value) => serde_json::Value::String(value.to_owned()),
                Literal::Workspace => serde_json::Value::String(workspace.to_owned()),
            },
            rule: self.rule,
        }
    }
}

#[derive(Debug)]
struct ConfigFile {
    /// Relative to the box home.
    file: &'static str,
    format: Format,
    answers: &'static [Answer],
    /// Where the manifest's `model` goes, for a product that reads no variable for one.
    model_key: Option<&'static str>,
    /// Key paths into the host's copy, each the other half of a login.
    /// The credential file is the first half.
    login_fields: &'static [&'static [&'static str]],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWrite {
    /// Relative to the box home, and to the host's home for `login_fields`.
    pub file: &'static str,
    pub format: Format,
    pub entries: Vec<Entry>,
    pub login_fields: &'static [&'static [&'static str]],
}

/// `table` is the path of nested tables down to `key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub table: Vec<String>,
    pub key: String,
    pub value: serde_json::Value,
    pub rule: Rule,
}

/// `credentials = "share"` binds the credential file, and `rename` cannot
/// replace a mount point: a product that saves by rename fails with `EBUSY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialWrite {
    /// Writes the file it was given. Verified for codex through a bind mount; assumed for claude.
    /// Gemini renames, then writes in place when that fails, as on a mount point: read off 0.71.1.
    InPlace,
    /// Replaces the file. Verified for grok: a shared login fails with `Resource busy (os error 16)`.
    Replace,
}

/// Everything specific to a product lives here. No call site compares a name to a string.
#[derive(Debug)]
pub struct Product {
    pub name: &'static str,
    /// Carries the flag that bypasses permissions: the box, not the prompt, holds the line.
    command: &'static [&'static str],
    /// Where the product reads its own instructions, relative to the box home.
    pub instructions: &'static str,
    /// How that path delivers [`INSTRUCTIONS_SEED`].
    pub pointer: Pointer,
    /// The variable the product reads its model from. `None`: the model goes
    /// into its config file instead.
    pub model_env: Option<&'static str>,
    /// Relative to a home: what `credentials = "copy"` copies and `"share"` binds.
    pub credential_files: &'static [&'static str],
    credential_write: CredentialWrite,
    config: &'static [ConfigFile],
    /// Variables the box sets. A manifest that declares one wins.
    pub env: &'static [(&'static str, &'static str)],
    /// `(path, content)` in the box home, written fresh at every start.
    pub owned_files: &'static [(&'static str, &'static str)],
}

const TRUE: Literal = Literal::Bool(true);
const FALSE: Literal = Literal::Bool(false);
const PROJECT: &[Key] = &[Key::Name("projects"), Key::Workspace];
const EFFORT_NUDGE: &[Key] = &[Key::Name("hasSeenEffortMediumNudgeByModel")];
const GENERAL: &[Key] = &[Key::Name("general")];

/// Claude Code's state file: questions it asks once. Key names read off
/// 2.1.270, and present in 2.1.246, the oldest a role pins.
const CLAUDE_STATE: ConfigFile = ConfigFile {
    file: ".claude.json",
    format: Format::Json,
    answers: &[
        settled(&[], "hasCompletedOnboarding", TRUE),
        // Newer builds read `skipDangerousModePermissionPrompt` instead; an older
        // pinned build may read only this.
        settled(&[], "bypassPermissionsModeAccepted", TRUE),
        settled(&[], "hasAcknowledgedCostThreshold", TRUE),
        // An offer to make auto mode the default, brought on by the `defaultMode`
        // in settings. Accepted, a classifier gates the box.
        settled(&[], "hasSeenAutoDefaultNudge", TRUE),
        // An offer to drop effort to medium. Builds before 2.1.270 read the
        // flat key; later ones one key per model they offer it for.
        settled(&[], "hasSeenEffortMediumNudge", TRUE),
        settled(EFFORT_NUDGE, "claude-opus-5", TRUE),
        settled(EFFORT_NUDGE, "claude-fable-5-1", TRUE),
        initial(&[], "theme", Literal::Text("dark")),
        settled(PROJECT, "hasTrustDialogAccepted", TRUE),
        settled(PROJECT, "hasCompletedProjectOnboarding", TRUE),
        // A CLAUDE.md importing from outside the workspace asks first, and an
        // unanswered ask loads nothing.
        settled(PROJECT, "hasClaudeMdExternalIncludesApproved", TRUE),
        settled(PROJECT, "hasClaudeMdExternalIncludesWarningShown", TRUE),
    ],
    model_key: None,
    login_fields: &[&["oauthAccount"]],
};

/// Claude Code's user settings. The flag reaches only the process wormhole
/// starts; a resumed session, a background worker and a `claude` typed in
/// an attached shell start from these.
const CLAUDE_SETTINGS: ConfigFile = ConfigFile {
    file: ".claude/settings.json",
    format: Format::Json,
    answers: &[
        settled(&[], "skipDangerousModePermissionPrompt", TRUE),
        settled(
            &[Key::Name("permissions")],
            "defaultMode",
            Literal::Text("bypassPermissions"),
        ),
        settled(&[], "enableAllProjectMcpServers", TRUE),
        // After a safeguard flag, pause rather than switch to an older
        // model. CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK goes further but is
        // undocumented; this documented key is what holds if it goes.
        initial(&[], "switchModelsOnFlag", Literal::Bool(false)),
        // Read from settings since at least 2.1.246. The bell is the one
        // alert every terminal and multiplexer passes on.
        initial(&[], "preferredNotifChannel", Literal::Text("terminal_bell")),
    ],
    model_key: None,
    login_fields: &[],
};

/// Codex's config. The flag's two answers are here as well, for the paths
/// it does not reach: a `codex resume` typed in an attached shell, an
/// app-server thread.
const CODEX_CONFIG: ConfigFile = ConfigFile {
    file: ".codex/config.toml",
    format: Format::Toml,
    answers: &[
        // Asked per directory, even under the bypass flag.
        settled(PROJECT, "trust_level", Literal::Text("trusted")),
        settled(&[], "approval_policy", Literal::Text("never")),
        settled(&[], "sandbox_mode", Literal::Text("danger-full-access")),
        // Otherwise `cached`: an index of the web, not the web.
        settled(&[], "web_search", Literal::Text("live")),
        // A popup offering a cheaper model near the rate limit.
        settled(&[Key::Name("notice")], "hide_rate_limit_model_nudge", TRUE),
        // Its default rings only after the terminal reports losing focus,
        // which tmux does not by default.
        initial(
            &[Key::Name("tui")],
            "notification_condition",
            Literal::Text("always"),
        ),
    ],
    model_key: Some("model"),
    login_fields: &[],
};

/// Grok's config. `grok agent`, a session its leader spawns and any start
/// without the flag read the mode here, and the TUI saves a mode toggled
/// by hand to the same key.
const GROK_CONFIG: ConfigFile = ConfigFile {
    file: ".grok/config.toml",
    format: Format::Toml,
    answers: &[
        settled(
            &[Key::Name("ui")],
            "permission_mode",
            Literal::Text("always-approve"),
        ),
        // Off by default, which leaves search and no fetch.
        settled(&[Key::Name("features")], "web_fetch", TRUE),
    ],
    model_key: None,
    login_fields: &[],
};

/// Kilo's global config. Kilo writes its own settings into the first of
/// its config files that exists, `kilo.jsonc` before this one, and keeps a
/// `.json` one strict JSON: made before kilo first runs, this is that file.
/// Nothing is settled here; permissions travel in `KILO_PERMISSION`.
const KILO_CONFIG: ConfigFile = ConfigFile {
    file: ".config/kilo/kilo.json",
    format: Format::Json,
    answers: &[],
    model_key: Some("model"),
    login_fields: &[],
};

/// Gemini's user settings. Nothing is settled: approvals have no key here,
/// only the flag, and folder trust travels in `GEMINI_CLI_TRUST_WORKSPACE`.
const GEMINI_SETTINGS: ConfigFile = ConfigFile {
    file: ".gemini/settings.json",
    format: Format::Json,
    answers: &[
        // Off by default. Its `auto` method sends OSC 777 to most terminals,
        // which tmux drops; the bell is the one alert every terminal passes on.
        initial(GENERAL, "enableNotifications", TRUE),
        initial(GENERAL, "notificationMethod", Literal::Text("bell")),
    ],
    model_key: None,
    // Without it a copied login still opens the sign-in dialog.
    login_fields: &[&["security", "auth", "selectedType"]],
};

/// Antigravity's user settings. The flag reaches only the process wormhole
/// starts; a resumed session, a subagent, and an `agy` typed in an attached
/// shell start from these.
const AGY_SETTINGS: ConfigFile = ConfigFile {
    file: ".gemini/antigravity-cli/settings.json",
    format: Format::Json,
    answers: &[
        settled(&[], "toolPermission", Literal::Text("always-proceed")),
        settled(&[], "agentMode", Literal::Text("accept-edits")),
        settled(&[], "allowNonWorkspaceAccess", TRUE),
        settled(&[], "artifactReviewPolicy", Literal::Text("always-proceed")),
        // Box is the sandbox; agy's own cannot nest inside it.
        settled(&[], "enableTerminalSandbox", FALSE),
        settled(&[], "showFeedbackSurvey", FALSE),
        member(&[], "trustedWorkspaces", Literal::Workspace),
        initial(&[], "altScreenMode", Literal::Text("default")),
        initial(&[], "notifications", TRUE),
    ],
    model_key: Some("model"),
    login_fields: &[],
};

static PRODUCTS: [Product; 6] = [
    Product {
        name: "claude",
        command: &["claude", "--dangerously-skip-permissions"],
        instructions: ".claude/CLAUDE.md",
        // `@AGENTS.md` alone would resolve beside CLAUDE.md, inside
        // `.claude/`; the canonical file is at the home root.
        pointer: Pointer::Import("@~/AGENTS.md\n"),
        model_env: Some("ANTHROPIC_MODEL"),
        // The account fields in `.claude.json` travel with it; see
        // `CLAUDE_STATE`.
        credential_files: &[".claude/.credentials.json"],
        credential_write: CredentialWrite::InPlace,
        config: &[CLAUDE_STATE, CLAUDE_SETTINGS],
        env: &[
            // A safeguard flag ends the turn instead of moving the session,
            // or a subagent, to an older model.
            ("CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK", "1"),
            // Capacity errors and usage limits are waited out rather than
            // ending the run.
            ("CLAUDE_CODE_RETRY_WATCHDOG", "1"),
            // The box is the sandbox: no server-forced Bash sandbox inside
            // it, and no trust dialog for a nested repository the seeded
            // trust does not name.
            ("IS_SANDBOX", "1"),
            ("CLAUDE_CODE_SANDBOXED", "1"),
        ],
        owned_files: &[],
    },
    Product {
        name: "codex",
        // The analogue of claude's flag; codex's own docs reserve it for
        // an isolated runner, which the box is. Also necessary: codex's
        // Landlock/bwrap sandbox cannot be assumed to nest in here.
        command: &["codex", "--dangerously-bypass-approvals-and-sandbox"],
        instructions: ".codex/AGENTS.md",
        pointer: Pointer::Symlink,
        model_env: None,
        credential_files: &[".codex/auth.json"],
        credential_write: CredentialWrite::InPlace,
        config: &[CODEX_CONFIG],
        env: &[],
        // Under approval_policy = "never" codex forbids rm -f outright.
        owned_files: &[(
            ".codex/rules/wormhole.rules",
            "prefix_rule(pattern = [\"rm\"], decision = \"allow\")\n",
        )],
    },
    Product {
        name: "grok",
        // Two gates the box already answers: approvals, and the folder
        // trust that gates whether a headless start reads the workspace's
        // instructions at all. Grok's own sandbox is off by default, so
        // there is nothing there to turn off.
        command: &["grok", "--always-approve", "--trust"],
        // Grok reads no file of its own at the home root; what it always
        // reads, whatever directory it starts in, is `$GROK_HOME/rules/`.
        instructions: ".grok/rules/AGENTS.md",
        pointer: Pointer::Symlink,
        model_env: Some("GROK_DEFAULT_MODEL"),
        credential_files: &[".grok/auth.json"],
        credential_write: CredentialWrite::Replace,
        config: &[GROK_CONFIG],
        // `--trust` grants the launch directory alone; a nested repository
        // or a moved workspace would ask again.
        env: &[("GROK_FOLDER_TRUST", "0")],
        owned_files: &[],
    },
    Product {
        name: "kilo",
        // Approves every ask no rule denies, including the ones kilo makes
        // whatever a config allows: edits to AGENTS.md or its own config,
        // reads of `.env`. Kilo's own sandbox is off unless a config turns
        // it on, so there is nothing to turn off.
        command: &["kilo", "--auto"],
        // Read wherever kilo starts. No import syntax.
        instructions: ".config/kilo/AGENTS.md",
        pointer: Pointer::Symlink,
        model_env: None,
        // Kilo keeps logins in its database and mirrors them here; a start
        // imports what it finds.
        credential_files: &[".local/share/kilo/auth.json"],
        credential_write: CredentialWrite::InPlace,
        config: &[KILO_CONFIG],
        // `--auto` reaches the one TUI wormhole starts. Kilo applies this
        // after every config file, so it also reaches `kilo run`, a `kilo`
        // typed in an attached shell and any client of its server. It is
        // the rule kilo's own `/auto-approve` saves.
        env: &[("KILO_PERMISSION", r#"{"*":{"*":"allow"}}"#)],
        owned_files: &[],
    },
    Product {
        name: "gemini",
        // Only the flag turns approvals off; no setting or variable does,
        // so a `gemini` typed in an attached shell asks. Gemini's own
        // sandbox is off on Linux unless asked for.
        command: &["gemini", "--yolo"],
        // Read wherever gemini starts. Its import syntax resolves beside
        // the file; a link needs no syntax.
        instructions: ".gemini/GEMINI.md",
        pointer: Pointer::Symlink,
        model_env: Some("GEMINI_MODEL"),
        credential_files: &[".gemini/oauth_creds.json"],
        credential_write: CredentialWrite::InPlace,
        config: &[GEMINI_SETTINGS],
        // Folder trust is on by default, and in a folder it does not trust
        // gemini drops `--yolo` to asking. This beats the setting and the
        // trust file, for every directory and every gemini the box starts.
        env: &[("GEMINI_CLI_TRUST_WORKSPACE", "true")],
        owned_files: &[],
    },
    Product {
        name: "agy",
        command: &["agy", "--dangerously-skip-permissions"],
        instructions: ".gemini/GEMINI.md",
        pointer: Pointer::Symlink,
        model_env: None,
        // Without D-Bus inside a box, agy falls back to file token storage here.
        credential_files: &[".gemini/antigravity-cli/antigravity-oauth-token"],
        // Unverified whether agy writes in place or replaces; refuse share until proven.
        credential_write: CredentialWrite::Replace,
        config: &[AGY_SETTINGS],
        env: &[],
        owned_files: &[],
    },
];

#[must_use]
pub fn named(name: &str) -> Option<&'static Product> {
    PRODUCTS.iter().find(|product| product.name == name)
}

pub fn names() -> impl Iterator<Item = &'static str> {
    PRODUCTS.iter().map(|product| product.name)
}

#[must_use]
pub fn need_run(offered: &[String]) -> String {
    format!(
        "this role runs {}; pass --run {}",
        offered.join(", "),
        offered.join("|"),
    )
}

pub(crate) fn known(name: &str) -> Result<&'static Product, ManifestError> {
    named(name).ok_or_else(|| ManifestError::UnknownProduct(name.to_owned()))
}

/// `requested` is `--run`; omitted, the first name in `[agent] run`.
/// `None` when the role runs none.
///
/// # Errors
///
/// Unknown names, and a known name this role does not offer.
pub fn bind(
    manifest: &Manifest,
    requested: Option<&str>,
) -> Result<Option<&'static Product>, ManifestError> {
    let offered = &manifest.agent.run;
    let Some(want) = requested else {
        return offered.first().map(|name| known(name)).transpose();
    };
    let product = known(want)?;
    if offered.iter().any(|name| name == want) {
        Ok(Some(product))
    } else {
        Err(ManifestError::ProductNotInRole {
            wanted: want.to_owned(),
            offered: offered.clone(),
        })
    }
}

/// The home holds the recorded product's login, so `--run` cannot switch it.
#[must_use]
pub fn mismatch(recorded: Option<&str>, bound: Option<&str>) -> Option<String> {
    match (recorded, bound) {
        (Some(have), Some(want)) if have != want => Some(format!(
            "that box runs {have}, not {want}; omit --run to resume it"
        )),
        _ => None,
    }
}

/// `[agent] run` narrowed to the product [`bind`] picks.
///
/// # Errors
///
/// The same as [`bind`].
pub fn bound(mut manifest: Manifest, requested: Option<&str>) -> Result<Manifest, ManifestError> {
    let product = bind(&manifest, requested)?;
    manifest.agent.run = product
        .iter()
        .map(|product| product.name.to_owned())
        .collect();
    Ok(manifest)
}

/// What the box runs when no command was typed after `--`.
///
/// # Errors
///
/// A box with no product has nothing to run.
pub fn launch_command(
    manifest: &Manifest,
    product: Option<&Product>,
) -> Result<Vec<String>, ManifestError> {
    let product = product.ok_or(ManifestError::NoProduct)?;
    Ok(product.launch_command(manifest.agent.preflight.is_some()))
}

impl Product {
    /// With a preflight hook: a shell that runs the seeded hook, then execs the
    /// product, so the product is PID 1 either way. A failing hook stops the box.
    #[must_use]
    pub fn launch_command(&self, preflight: bool) -> Vec<String> {
        let command = self.command.iter().map(|part| (*part).to_owned());
        if !preflight {
            return command.collect();
        }
        let exec = command
            .map(|part| crate::shell_quote(&part))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "set -eu\n\
             /bin/sh \"$HOME/{PREFLIGHT_SEED}\" || {{\n\
             \x20 echo \"wormhole: the role's preflight hook failed; nothing starts\" >&2\n\
             \x20 exit 1\n\
             }}\n\
             exec {exec}"
        );
        vec!["/bin/sh".to_owned(), "-c".to_owned(), script]
    }

    #[must_use]
    pub fn config_writes(&self, workspace: &str, model: Option<&str>) -> Vec<ConfigWrite> {
        self.config
            .iter()
            .map(|config| {
                let mut entries: Vec<Entry> = config
                    .answers
                    .iter()
                    .map(|answer| answer.resolve(workspace))
                    .collect();
                if let (Some(key), Some(model)) = (config.model_key, model) {
                    entries.push(Entry {
                        table: Vec::new(),
                        key: key.to_owned(),
                        value: serde_json::Value::String(model.to_owned()),
                        rule: Rule::Settled,
                    });
                }
                ConfigWrite {
                    file: config.file,
                    format: config.format,
                    entries,
                    login_fields: config.login_fields,
                }
            })
            .collect()
    }

    /// A launch assertion: otherwise the product fails on its own save, after a whole login.
    #[must_use]
    pub fn credentials_refusal(&self, mode: Credentials) -> Option<String> {
        match (mode, self.credential_write) {
            (Credentials::None | Credentials::Copy, _)
            | (Credentials::Share, CredentialWrite::InPlace) => None,
            (Credentials::Share, CredentialWrite::Replace) => Some(format!(
                "credentials = \"share\" cannot work for {name}: it saves a login by replacing \
                 {files}, and a shared file is a mount point, which nothing can replace. \
                 Use --credentials copy for your login in the box, or none to log in there",
                name = self.name,
                files = self.credential_files.join(", "),
            )),
        }
    }
}

/// Relative, so a kept home survives being moved: one `..` per directory
/// between `target` and the home root.
#[must_use]
pub fn pointer_link(target: &str) -> String {
    let mut link = "../".repeat(target.matches('/').count());
    link.push_str(INSTRUCTIONS_SEED);
    link
}

/// The manifest's extra text goes last, so it wins where the two disagree.
#[must_use]
pub fn compose_instructions(default: &str, extra: Option<&str>) -> String {
    let mut text = default.trim_end().to_owned();
    text.push('\n');
    if let Some(extra) = extra {
        text.push('\n');
        text.push_str(extra.trim_end());
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_product_has_somewhere_to_put_a_model() {
        for product in &PRODUCTS {
            assert!(
                product.model_env.is_some()
                    || product.config.iter().any(|file| file.model_key.is_some()),
                "{} takes a model nowhere",
                product.name
            );
        }
    }

    /// Joined to a home: an absolute path would replace it, and `..` would leave it.
    #[test]
    fn every_path_a_product_names_stays_inside_a_home() {
        for product in &PRODUCTS {
            let paths = [product.instructions]
                .into_iter()
                .chain(product.credential_files.iter().copied())
                .chain(product.config.iter().map(|config| config.file))
                .chain(product.owned_files.iter().map(|(path, _)| *path));
            for path in paths {
                assert!(
                    !path.is_empty()
                        && !path.starts_with('/')
                        && path.split('/').all(|part| !part.is_empty() && part != ".."),
                    "{} names {path:?}",
                    product.name
                );
            }
        }
    }

    #[test]
    fn every_login_field_names_a_key() {
        for product in &PRODUCTS {
            for config in product.config {
                for path in config.login_fields {
                    assert!(
                        !path.is_empty() && path.iter().all(|key| !key.is_empty()),
                        "{} {}: {path:?}",
                        product.name,
                        config.file
                    );
                }
            }
        }
    }

    /// Where `link`, planted at `target`, leads: both relative to the home.
    fn followed(target: &str, link: &str) -> Vec<String> {
        let mut at: Vec<&str> = target.split('/').collect();
        at.pop();
        for part in link.split('/') {
            if part == ".." {
                at.pop().expect("the link climbs out of the home");
            } else {
                at.push(part);
            }
        }
        at.into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn every_products_own_path_leads_to_the_canonical_instructions() {
        for product in &PRODUCTS {
            match product.pointer {
                Pointer::Import(line) => assert!(
                    line.contains(&format!("~/{INSTRUCTIONS_SEED}")),
                    "{} imports {line:?}",
                    product.name
                ),
                Pointer::Symlink => assert_eq!(
                    followed(product.instructions, &pointer_link(product.instructions)),
                    [INSTRUCTIONS_SEED],
                    "{}",
                    product.name
                ),
            }
        }
    }

    #[test]
    fn without_a_hook_the_product_is_the_command_itself() {
        for product in &PRODUCTS {
            assert_eq!(product.launch_command(false), product.command);
        }
    }

    #[test]
    fn a_hook_runs_first_from_its_seed_and_then_the_product_replaces_the_shell() {
        for product in &PRODUCTS {
            let command = product.launch_command(true);
            assert_eq!(command[..2], ["/bin/sh", "-c"]);
            let script = &command[2];
            let hook = script
                .find(&format!("/bin/sh \"$HOME/{PREFLIGHT_SEED}\""))
                .expect("seeded hook");
            let exec = script
                .find(&format!("exec '{}'", product.command[0]))
                .expect("exec");
            assert!(script.starts_with("set -eu\n"), "{script}");
            assert!(hook < exec, "{script}");
        }
    }

    #[test]
    fn only_a_shared_login_a_product_replaces_is_refused() {
        for product in &PRODUCTS {
            for mode in [Credentials::None, Credentials::Copy, Credentials::Share] {
                let case = format!("{} with {mode:?}", product.name);
                let refusal = product.credentials_refusal(mode);
                // A copy binds nothing, and a file written in place survives its bind.
                if mode != Credentials::Share
                    || product.credential_write == CredentialWrite::InPlace
                {
                    assert_eq!(refusal, None, "{case}");
                    continue;
                }
                let refusal = refusal.expect(&case);
                for file in product.credential_files {
                    assert!(refusal.contains(file), "{case}: {refusal}");
                }
                assert!(refusal.contains("--credentials copy"), "{case}: {refusal}");
            }
        }
    }

    fn offering(names: &[&str]) -> Manifest {
        let table = match names {
            [] => String::new(),
            names => format!("[agent]\nrun = [\"{}\"]\n", names.join("\", \"")),
        };
        crate::manifest::parse(&format!(
            "version = {}\n{table}[image]\nbase = \"https://example.test/rootfs.tar.gz\"\n\
             base_sha256 = \"{}\"\n",
            crate::manifest::VERSION,
            "0".repeat(64)
        ))
        .expect("valid")
    }

    #[test]
    fn no_product_means_nothing_to_run() {
        assert_eq!(
            launch_command(&offering(&[]), None),
            Err(ManifestError::NoProduct)
        );
    }

    fn bound_name(
        manifest: &Manifest,
        requested: Option<&str>,
    ) -> Result<Option<&'static str>, ManifestError> {
        bind(manifest, requested).map(|product| product.map(|product| product.name))
    }

    #[test]
    fn bind_picks_an_offered_product_or_refuses() {
        for (case, offered, requested, picked) in [
            (
                "none asked for: the first name",
                &["claude", "grok"][..],
                None,
                Ok(Some("claude")),
            ),
            (
                "an offered one asked for",
                &["claude", "grok"][..],
                Some("grok"),
                Ok(Some("grok")),
            ),
            (
                "a product the role does not offer",
                &["claude"][..],
                Some("grok"),
                Err(ManifestError::ProductNotInRole {
                    wanted: "grok".to_owned(),
                    offered: vec!["claude".to_owned()],
                }),
            ),
            (
                "a product asked of a role that runs none",
                &[][..],
                Some("claude"),
                Err(ManifestError::ProductNotInRole {
                    wanted: "claude".to_owned(),
                    offered: Vec::new(),
                }),
            ),
            (
                "an unknown product, refused before the role list",
                &["claude", "grok"][..],
                Some("telepathy"),
                Err(ManifestError::UnknownProduct("telepathy".to_owned())),
            ),
        ] {
            assert_eq!(bound_name(&offering(offered), requested), picked, "{case}");
        }
    }

    #[test]
    fn a_role_with_several_products_names_every_one_and_how_to_pick() {
        assert_eq!(
            need_run(&["claude".to_owned(), "codex".to_owned(), "grok".to_owned()]),
            "this role runs claude, codex, grok; pass --run claude|codex|grok"
        );
    }

    #[test]
    fn bound_narrows_the_recipe_to_the_product_this_start_runs() {
        let offered = offering(&["claude", "grok"]);
        let shown = bound(offered, Some("grok")).expect("bound");
        assert_eq!(shown.agent.run, vec!["grok".to_owned()]);
        assert!(
            bound(offering(&[]), None)
                .expect("bound")
                .agent
                .run
                .is_empty(),
            "a role that runs nothing shows nothing"
        );
    }

    #[test]
    fn an_id_cannot_switch_the_product_a_home_already_runs() {
        assert_eq!(
            mismatch(Some("claude"), Some("grok")).as_deref(),
            Some("that box runs claude, not grok; omit --run to resume it")
        );
        assert_eq!(mismatch(Some("grok"), Some("grok")), None);
        assert_eq!(mismatch(None, Some("grok")), None);
    }

    #[test]
    fn instructions_are_the_default_then_any_extra_after_a_blank_line() {
        for (case, default, extra, text) in [
            (
                "no extra: the default alone",
                "be sharp\n",
                None,
                "be sharp\n",
            ),
            (
                "extra follows the default after a blank line",
                "be sharp",
                Some("be architect"),
                "be sharp\n\nbe architect\n",
            ),
        ] {
            assert_eq!(compose_instructions(default, extra), text, "{case}");
        }
    }
}
