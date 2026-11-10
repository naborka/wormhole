//! The products a box can run, and everything wormhole knows about each
//! one: its command, where it reads its instructions, where its login
//! lives, and what a start writes into its own config.

use crate::manifest::{Credentials, Manifest, ManifestError, PREFLIGHT_SEED};

/// The one file every product's instructions live in, at the box home
/// root. A start writes it once and plants a pointer at the path the
/// product reads, so the text exists exactly once, whoever runs.
pub const INSTRUCTIONS_SEED: &str = "AGENTS.md";

/// How a product's own instructions path delivers the canonical file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// A file whose whole content is an import line the product follows.
    Import(&'static str),
    /// A symlink to the canonical file, for a product with no import syntax.
    Symlink,
}

/// Whether what a start writes replaces what the file already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// The box settles it, so every start writes it over whatever a past
    /// session left there.
    Settled,
    /// A starting point, written only where the file has no value: a
    /// choice the product or its user makes later survives.
    Initial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
}

/// A table on the way to a key a start writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Name(&'static str),
    /// The box's workspace path, which products keep per-directory answers
    /// under.
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Literal {
    Bool(bool),
    Text(&'static str),
}

/// One key a start writes, as the table spells it.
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
            },
            rule: self.rule,
        }
    }
}

/// One of a product's own config files, and what a start writes into it.
#[derive(Debug)]
struct ConfigFile {
    /// Relative to the box home.
    file: &'static str,
    format: Format,
    answers: &'static [Answer],
    /// Where the manifest's `model` goes, for a product that reads no
    /// variable for one.
    model_key: Option<&'static str>,
    /// Top-level fields of the host's own copy that are the other half of
    /// a login handed over; the credential file is the first.
    login_fields: &'static [&'static str],
}

/// A config file as one start writes it, every value resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWrite {
    /// Relative to the box home, and to the host's home for `login_fields`.
    pub file: &'static str,
    pub format: Format,
    pub entries: Vec<Entry>,
    pub login_fields: &'static [&'static str],
}

/// One value, written at `key` inside the nested `table`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub table: Vec<String>,
    pub key: String,
    pub value: serde_json::Value,
    pub rule: Rule,
}

/// How a product saves a login, which decides whether its credential file
/// can be a shared one: `credentials = "share"` binds that file, and a
/// bind mount is a mount point, which `rename` cannot replace. A product
/// that writes a new file and renames it over the old therefore fails
/// with `EBUSY`, inside the box, after a whole login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialWrite {
    /// Writes the file it was given. Verified for codex by saving a
    /// login through a bind mount; assumed for claude, whose roles ship
    /// `credentials = "none"`.
    InPlace,
    /// Replaces the file. Verified for grok, which fails a shared login
    /// with `Failed to save credentials: Resource busy (os error 16)`.
    Replace,
}

/// One product wormhole knows how to launch. Everything specific to a
/// product lives here; a call site that compares a name to a string
/// instead of asking this table is the bug this table exists to prevent.
#[derive(Debug)]
pub struct Product {
    pub name: &'static str,
    /// Permissions are bypassed because the box, not the prompt, is what
    /// holds the line.
    command: &'static [&'static str],
    /// Where the product reads its own instructions, relative to the box
    /// home.
    pub instructions: &'static str,
    /// How that path delivers [`INSTRUCTIONS_SEED`].
    pub pointer: Pointer,
    /// The variable the product reads its model from; `None` means the
    /// model is written into its config file instead. Every product does
    /// one or the other, or a manifest's `model` would go nowhere.
    pub model_env: Option<&'static str>,
    /// The files, relative to a home, that hold the product's login: what
    /// `credentials = "copy"` copies and `"share"` binds.
    pub credential_files: &'static [&'static str],
    credential_write: CredentialWrite,
    /// Every question the box existing already answers.
    config: &'static [ConfigFile],
    /// Variables the box sets, for what it settles that no config file
    /// holds. A manifest that declares one means it and wins.
    pub env: &'static [(&'static str, &'static str)],
    /// Files the box owns in the home, as `(path, content)`, written fresh
    /// at every start.
    pub owned_files: &'static [(&'static str, &'static str)],
}

const TRUE: Literal = Literal::Bool(true);
const PROJECT: &[Key] = &[Key::Name("projects"), Key::Workspace];
const EFFORT_NUDGE: &[Key] = &[Key::Name("hasSeenEffortMediumNudgeByModel")];

/// Claude Code's state file: questions it asks once. Key names read off
/// Claude Code 2.1.270, and present in 2.1.246, the oldest a role pins.
const CLAUDE_STATE: ConfigFile = ConfigFile {
    file: ".claude.json",
    format: Format::Json,
    answers: &[
        settled(&[], "hasCompletedOnboarding", TRUE),
        // Newer builds read `skipDangerousModePermissionPrompt` instead and
        // move this one there themselves; an older pinned build may read
        // only this.
        settled(&[], "bypassPermissionsModeAccepted", TRUE),
        settled(&[], "hasAcknowledgedCostThreshold", TRUE),
        // An offer to make auto mode the default, brought on by the
        // `defaultMode` the settings carry. Accepted, the box is gated by a
        // classifier.
        settled(&[], "hasSeenAutoDefaultNudge", TRUE),
        // An offer to drop effort to medium. Builds before 2.1.270 read the
        // flat key; later ones one key per model they offer it for.
        settled(&[], "hasSeenEffortMediumNudge", TRUE),
        settled(EFFORT_NUDGE, "claude-opus-5", TRUE),
        settled(EFFORT_NUDGE, "claude-fable-5-1", TRUE),
        initial(&[], "theme", Literal::Text("dark")),
        settled(PROJECT, "hasTrustDialogAccepted", TRUE),
        settled(PROJECT, "hasCompletedProjectOnboarding", TRUE),
        // A CLAUDE.md importing from outside the workspace asks first, and
        // an unanswered ask loads nothing. The box can import only what it
        // can see.
        settled(PROJECT, "hasClaudeMdExternalIncludesApproved", TRUE),
        settled(PROJECT, "hasClaudeMdExternalIncludesWarningShown", TRUE),
    ],
    model_key: None,
    login_fields: &["oauthAccount"],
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

static PRODUCTS: [Product; 4] = [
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
        // Codex has no import syntax, so the pointer is a symlink.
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
];

/// The product called `name`, if wormhole can launch one.
#[must_use]
pub fn named(name: &str) -> Option<&'static Product> {
    PRODUCTS.iter().find(|product| product.name == name)
}

/// Every product wormhole can launch, in the table's order.
pub fn names() -> impl Iterator<Item = &'static str> {
    PRODUCTS.iter().map(|product| product.name)
}

/// Why a start that did not name a product cannot go on.
///
/// Several products are several boxes. The first name in the list is not
/// an answer: that would silently open a claude home when the last session
/// was grok. `--run` is how a script names one; a terminal is shown the
/// same list the panel's `n` already uses.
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

/// The product this start runs. `requested` is `--run`; omitted, the
/// first name in `[agent] run`. `None` when the role runs none.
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

/// Why `--id` cannot take `--run` for a different product, when it
/// cannot. The recorded product is the home's; switching it would put
/// the new CLI in the old login's directory.
#[must_use]
pub fn mismatch(recorded: Option<&str>, bound: Option<&str>) -> Option<String> {
    match (recorded, bound) {
        (Some(have), Some(want)) if have != want => Some(format!(
            "that box runs {have}, not {want}; omit --run to resume it"
        )),
        _ => None,
    }
}

/// The recipe as a screen shows it for one start: `[agent] run` narrowed
/// to the product [`bind`] picks.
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
    /// What the box runs. With a preflight hook that is a shell which runs
    /// the seeded hook and then replaces itself with the product, so the
    /// product is PID 1 and owns the terminal either way. A failing hook
    /// stops the box.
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

    /// Every config file a start writes, every value resolved: the table's
    /// answers at this workspace, and the manifest's `model` where the
    /// product reads it from a file.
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

    /// Why a start cannot hand the box the login it asked for, when it
    /// cannot. A launch assertion: the alternative is the product failing
    /// on its own save, after a whole login, with an `EBUSY` nothing in
    /// the box explains.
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

/// What a `Pointer::Symlink` at `target` holds. Relative, so a kept home
/// survives being moved: one `..` per directory between the product's own
/// path and the home root the canonical file sits at.
#[must_use]
pub fn pointer_link(target: &str) -> String {
    let mut link = "../".repeat(target.matches('/').count());
    link.push_str(INSTRUCTIONS_SEED);
    link
}

/// The instructions file a box gets: the built-in text, then the
/// manifest's extra ones after a blank line, so they win where they
/// disagree.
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

    /// A manifest's `model` must have somewhere to go: a variable the
    /// product reads, or a key in a config file a start writes. A product
    /// with neither would take a `model` and silently drop it.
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

    /// Every path in the table is joined to a home, the box's or the
    /// host's. An absolute one would replace that home, and `..` would
    /// leave it.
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

    /// The text exists once, at the home root. An import has to spell the
    /// home out, because a bare `@AGENTS.md` resolves beside the file that
    /// imports it; a symlink has to climb back from wherever the product
    /// reads.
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

    /// The hook runs from its seeded copy in the box home, so a role's
    /// hook works even though the role directory is not in the box. The
    /// product then replaces the shell, so it is PID 1 and owns the
    /// terminal.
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

    /// `share` binds the credential file itself, and a rename onto a
    /// mount point is `EBUSY`. Refused before the box starts, because the
    /// failure otherwise lands inside the box as `Resource busy (os error
    /// 16)` after a whole login.
    #[test]
    fn a_product_that_replaces_its_login_file_is_refused_a_shared_one() {
        for product in &PRODUCTS {
            let refusal = product.credentials_refusal(Credentials::Share);
            match product.credential_write {
                CredentialWrite::InPlace => assert_eq!(refusal, None, "{}", product.name),
                CredentialWrite::Replace => {
                    let refusal = refusal.expect("refused");
                    for file in product.credential_files {
                        assert!(refusal.contains(file), "{refusal}");
                    }
                    assert!(refusal.contains("--credentials copy"), "{refusal}");
                }
            }
        }
    }

    /// Only a share binds anything. A copy is a plain file in the box
    /// home, which any product may replace.
    #[test]
    fn a_copy_is_never_refused_because_nothing_is_bound() {
        for product in &PRODUCTS {
            for mode in [Credentials::None, Credentials::Copy] {
                assert_eq!(product.credentials_refusal(mode), None, "{}", product.name);
            }
        }
    }

    /// A manifest whose role offers `names`, in that order.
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
    fn bind_picks_the_first_name_when_none_is_asked_for() {
        let manifest = offering(&["claude", "grok"]);
        assert_eq!(bound_name(&manifest, None), Ok(Some("claude")));
        assert_eq!(bound_name(&manifest, Some("grok")), Ok(Some("grok")));
    }

    /// The words a start says when it cannot guess which box. Pinned here
    /// so the CLI, the picker backing out, and the docs cannot drift.
    #[test]
    fn a_role_with_several_products_names_every_one_and_how_to_pick() {
        assert_eq!(
            need_run(&["claude".to_owned(), "codex".to_owned(), "grok".to_owned()]),
            "this role runs claude, codex, grok; pass --run claude|codex|grok"
        );
    }

    #[test]
    fn bind_refuses_a_product_the_role_does_not_offer() {
        let manifest = offering(&["claude"]);
        assert_eq!(
            bound_name(&manifest, Some("grok")),
            Err(ManifestError::ProductNotInRole {
                wanted: "grok".to_owned(),
                offered: vec!["claude".to_owned()],
            })
        );
        assert_eq!(
            bound_name(&offering(&[]), Some("claude")),
            Err(ManifestError::ProductNotInRole {
                wanted: "claude".to_owned(),
                offered: Vec::new(),
            })
        );
    }

    #[test]
    fn bind_refuses_an_unknown_product_before_the_role_list() {
        let manifest = offering(&["claude", "grok"]);
        assert_eq!(
            bound_name(&manifest, Some("telepathy")),
            Err(ManifestError::UnknownProduct("telepathy".to_owned()))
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
    fn instructions_are_the_default_alone_when_no_extra_exist() {
        assert_eq!(compose_instructions("be sharp\n", None), "be sharp\n");
    }

    /// A blank line keeps the two texts apart.
    #[test]
    fn extra_instructions_follow_the_default_after_a_blank_line() {
        let text = compose_instructions("be sharp", Some("be architect"));
        assert_eq!(text, "be sharp\n\nbe architect\n");
    }
}
