//! The command lines wormhole reads, and how a child's wait status
//! becomes our exit code.

use std::fmt;

/// How the box's root filesystem is made out of its image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RootMode {
    /// A writable `cp --reflink` copy of the image, thrown away on exit.
    /// Free where reflink applies and a multi-second physical copy of the
    /// whole image where it does not — which is every ext4 host.
    #[default]
    Copy,
    /// The image itself, bound read-only, with a tmpfs over the few paths
    /// that must be writable. No copy at all, so a box starts in the time
    /// it takes to mount.
    ///
    /// The trade is real and is the point: the box can no longer install a
    /// package at run time. Today it can, and throws the result away when
    /// it exits.
    Readonly,
}

impl fmt::Display for RootMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RootMode::Copy => write!(f, "copy"),
            RootMode::Readonly => write!(f, "readonly"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    CredentialsWithoutMode,
    CredentialsNotAMode(String),
    AttachUsage,
    RoleWithoutName,
    RunWithoutName,
    IdWithoutValue,
    NewAndId,
    AliasWithoutName,
    UnusableAlias(String),
    EnvWithoutName,
    UnusableEnvName(String),
    BoxUsage,
    PsUsage,
    RemoveUsage,
    ResetUsage,
    RenameUsage,
    GcUsage,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::CredentialsWithoutMode => {
                write!(f, "--credentials needs none, copy or share")
            }
            ParseError::CredentialsNotAMode(value) => {
                write!(f, "--credentials wants none, copy or share, not {value}")
            }
            ParseError::AttachUsage => {
                write!(
                    f,
                    "usage: wormhole attach <id|name> [-- <command> [args...]]"
                )
            }
            ParseError::RoleWithoutName => write!(f, "--role needs a name"),
            ParseError::RunWithoutName => {
                let products: Vec<_> = crate::manifest::products().collect();
                write!(f, "--run needs one of {}", products.join(", "))
            }
            ParseError::AliasWithoutName => write!(f, "--as needs a name"),
            ParseError::EnvWithoutName => write!(f, "--env needs NAME or NAME=VALUE"),
            ParseError::UnusableEnvName(name) => write!(
                f,
                "{name:?} cannot name a variable; letters, digits and _ only, \
                 not starting with a digit"
            ),
            ParseError::UnusableAlias(value) => write!(
                f,
                "{value:?} cannot name a box; names are letters, digits, - and _, \
                 and never twelve hex characters, which is what an id is"
            ),
            ParseError::IdWithoutValue => write!(f, "--id needs a box id or name"),
            ParseError::NewAndId => write!(
                f,
                "--new starts another box and --id names an existing one; pick one"
            ),
            ParseError::BoxUsage => {
                let products: Vec<_> = crate::manifest::products().collect();
                write!(
                    f,
                    "usage: wormhole box [--role <name|dir|ref>] [--run {}] [--new | --id <id|name>] [--as <name>] [-- <command> [args...]]",
                    products.join("|")
                )
            }
            ParseError::PsUsage => write!(f, "usage: wormhole ps [--all | <id|name>]"),
            ParseError::RemoveUsage => write!(f, "usage: wormhole remove <id|name> [<id|name>...]"),
            ParseError::ResetUsage => write!(f, "usage: wormhole reset <id|name>"),
            ParseError::RenameUsage => write!(f, "usage: wormhole rename <id|name> <new name>"),
            ParseError::GcUsage => write!(
                f,
                "usage: wormhole gc [--delete [--unreferenced]] — \
                 `--unreferenced` widens what `--delete` takes and means nothing on its own"
            ),
        }
    }
}

/// Command line after `box` (and `build`, which shares `--role`):
/// `[--role <name|dir>] [-- <command> [args...]]`.
#[derive(Debug, PartialEq, Eq)]
pub struct BoxArgs {
    /// A role to use instead of the workspace's own manifest — a name in
    /// the config dir, or a directory when it has a path separator.
    pub role: Option<String>,
    /// Start this exact kept box again, by the id `wormhole ps --all`
    /// shows. `None` resumes the workspace's most recently used free box.
    pub id: Option<String>,
    /// Start another box in this workspace rather than resuming one. A
    /// workspace holds as many boxes as you make; each keeps its own home.
    pub new: bool,
    /// What to call this box, so it can be reached by that instead of by
    /// its twelve-character id. Set on the box this start makes or resumes.
    pub alias: Option<String>,
    /// A command that replaces the agent. `None` runs the agent.
    pub command: Option<Vec<String>>,
    /// Variables declared on the command line, on top of the manifest's.
    pub env: Vec<EnvArg>,
    /// Where this start's agent login comes from, when typed; `None`
    /// takes the manifest's answer.
    pub credentials: Option<crate::manifest::Credentials>,
    /// Which product this start runs, when typed; `None` takes the
    /// recorded product of `--id`, or asks when the role offers several.
    pub run: Option<String>,
}

/// One `--env` flag: a variable named with the host's value (`NAME`) or
/// with a spelled one (`NAME=VALUE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvArg {
    pub name: String,
    pub value: Option<String>,
}

fn parse_env_arg(text: &str) -> Result<EnvArg, ParseError> {
    let (name, value) = match text.split_once('=') {
        Some((name, value)) => (name, Some(value.to_owned())),
        None => (text, None),
    };
    let mut chars = name.chars();
    let named_like_one = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !named_like_one {
        return Err(ParseError::UnusableEnvName(name.to_owned()));
    }
    Ok(EnvArg {
        name: name.to_owned(),
        value,
    })
}

pub fn parse_box_args(args: &[String]) -> Result<BoxArgs, ParseError> {
    let mut parts = args.splitn(2, |a| a == "--");
    let before = parts.next().unwrap_or_default();
    let command = match parts.next() {
        None => None,
        Some([]) => return Err(ParseError::BoxUsage),
        Some(command) => Some(command.to_vec()),
    };
    let mut role = None;
    let mut id = None;
    let mut new = false;
    let mut alias = None;
    let mut env = Vec::new();
    let mut credentials = None;
    let mut run = None;
    let mut flags = before.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--env" => env.push(parse_env_arg(
                flags.next().ok_or(ParseError::EnvWithoutName)?,
            )?),
            "--run" => run = Some(flags.next().ok_or(ParseError::RunWithoutName)?.clone()),
            "--credentials" => {
                let mode = flags.next().ok_or(ParseError::CredentialsWithoutMode)?;
                credentials = Some(match mode.as_str() {
                    "none" => crate::manifest::Credentials::None,
                    "copy" => crate::manifest::Credentials::Copy,
                    "share" => crate::manifest::Credentials::Share,
                    other => return Err(ParseError::CredentialsNotAMode(other.to_owned())),
                });
            }
            "--role" => role = Some(flags.next().ok_or(ParseError::RoleWithoutName)?.clone()),
            "--as" => {
                let wanted = flags.next().ok_or(ParseError::AliasWithoutName)?;
                if !crate::home::is_usable_alias(wanted) {
                    return Err(ParseError::UnusableAlias(wanted.clone()));
                }
                alias = Some(wanted.clone());
            }
            "--id" => {
                // An id or an alias — which it is comes from the string
                // itself, and only the store can say whether either names
                // a box, so nothing is judged here.
                id = Some(flags.next().ok_or(ParseError::IdWithoutValue)?.clone());
            }
            "--new" => new = true,
            _ => return Err(ParseError::BoxUsage),
        }
    }
    // Naming a box and asking for another one are opposite instructions;
    // guessing which was meant would silently start the wrong box.
    if new && id.is_some() {
        return Err(ParseError::NewAndId);
    }
    Ok(BoxArgs {
        role,
        id,
        new,
        alias,
        command,
        env,
        credentials,
        run,
    })
}

/// Command line after the `attach` subcommand:
/// `<id> [--env NAME[=VALUE]]... [-- <command> [args...]]`.
#[derive(Debug, PartialEq, Eq)]
pub struct AttachArgs {
    /// The box to join: the id `wormhole ps` shows. The same id `--id`
    /// takes and `--all` lists — wormhole names a box exactly one way.
    pub id: String,
    /// What runs in the box: a shell unless a command follows `--`.
    pub command: Vec<String>,
    /// Variables set or refreshed for the box from here on.
    pub env: Vec<EnvArg>,
}

pub fn parse_attach_args(args: &[String]) -> Result<AttachArgs, ParseError> {
    let mut parts = args.splitn(2, |a| a == "--");
    let before = parts.next().unwrap_or_default();
    let command = match parts.next() {
        None => vec!["/bin/sh".to_owned()],
        Some([]) => return Err(ParseError::AttachUsage),
        Some(command) => command.to_vec(),
    };
    let [id, rest @ ..] = before else {
        return Err(ParseError::AttachUsage);
    };
    if id.starts_with('-') {
        return Err(ParseError::AttachUsage);
    }
    let mut env = Vec::new();
    let mut flags = rest.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--env" => env.push(parse_env_arg(
                flags.next().ok_or(ParseError::EnvWithoutName)?,
            )?),
            _ => return Err(ParseError::AttachUsage),
        }
    }
    Ok(AttachArgs {
        id: id.clone(),
        command,
        env,
    })
}

/// Command line after the `ps` subcommand: `[--all | <id|name>]`.
#[derive(Debug, PartialEq, Eq)]
pub enum PsArgs {
    Running,
    /// Every box this host keeps, not only the running ones. An idle box
    /// is the one you resume, so it has to be listable.
    All,
    /// One box, and the environment it runs under.
    One(String),
}

pub fn parse_ps_args(args: &[String]) -> Result<PsArgs, ParseError> {
    match args {
        [] => Ok(PsArgs::Running),
        [flag] if flag == "--all" || flag == "-a" => Ok(PsArgs::All),
        [wanted] if !is_flag(wanted) => Ok(PsArgs::One(wanted.clone())),
        _ => Err(ParseError::PsUsage),
    }
}

/// Command line after `rm`: the boxes to take away.
#[derive(Debug, PartialEq, Eq)]
pub struct RemoveArgs {
    /// Each one an id or the name somebody gave a box — the two forms
    /// every command that takes a box takes.
    pub ids: Vec<String>,
}

/// Whether an argument is a flag rather than the name of something.
///
/// One rule for every command that takes boxes by name, so `remove`,
/// `reset` and `rename` cannot disagree about whether `--foo` is a typo
/// or a box nobody has.
fn is_flag(arg: &str) -> bool {
    arg.starts_with('-')
}

pub fn parse_remove_args(args: &[String]) -> Result<RemoveArgs, ParseError> {
    if args.is_empty() || args.iter().any(|arg| is_flag(arg)) {
        return Err(ParseError::RemoveUsage);
    }
    Ok(RemoveArgs { ids: args.to_vec() })
}

/// Command line after `reset`: the one box to empty.
#[derive(Debug, PartialEq, Eq)]
pub struct ResetArgs {
    pub id: String,
}

pub fn parse_reset_args(args: &[String]) -> Result<ResetArgs, ParseError> {
    match args {
        [id] if !is_flag(id) => Ok(ResetArgs { id: id.clone() }),
        _ => Err(ParseError::ResetUsage),
    }
}

/// Command line after `rename`: the box, then what to call it.
#[derive(Debug, PartialEq, Eq)]
pub struct RenameArgs {
    pub id: String,
    pub alias: String,
}

pub fn parse_rename_args(args: &[String]) -> Result<RenameArgs, ParseError> {
    let [id, alias] = args else {
        return Err(ParseError::RenameUsage);
    };
    if is_flag(id) {
        return Err(ParseError::RenameUsage);
    }
    // The same rule `--as` is held to, asked in the same place: what may
    // name a box is one decision, and two spellings of it would drift.
    if !crate::home::is_usable_alias(alias) {
        return Err(ParseError::UnusableAlias(alias.clone()));
    }
    Ok(RenameArgs {
        id: id.clone(),
        alias: alias.clone(),
    })
}

/// Command line after `gc`: whether to give anything back, and how much.
///
/// Parsed straight into the sweep `gc` acts on, so the flags a person
/// typed and the policy the report and the delete loop both read are one
/// value rather than three that have to agree.
pub fn parse_gc_args(args: &[String]) -> Result<crate::gc::Sweep, ParseError> {
    let mut parsed = crate::gc::Sweep::default();
    for flag in args {
        match flag.as_str() {
            "--delete" => parsed.delete = true,
            "--unreferenced" => parsed.unreferenced = true,
            _ => return Err(ParseError::GcUsage),
        }
    }
    // On its own it widens nothing, so it is a half-typed
    // `--delete --unreferenced` and is answered as one.
    if parsed.unreferenced && !parsed.delete {
        return Err(ParseError::GcUsage);
    }
    Ok(parsed)
}

/// How the boxed child ended, as reported by `wait`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    Exited(i32),
    Signaled(i32),
}

/// The exit code a launch itself reports: the child's own code, or
/// the shell convention 128+signal when the child was killed.
pub fn exit_code(outcome: WaitOutcome) -> i32 {
    match outcome {
        WaitOutcome::Exited(code) => code,
        WaitOutcome::Signaled(signal) => 128 + signal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Spelled from the registry, so a product added there is offered
    /// wherever `--run` is explained.
    #[test]
    fn every_product_is_named_where_run_is_explained() {
        let usage = ParseError::BoxUsage.to_string();
        let bare = ParseError::RunWithoutName.to_string();
        for product in crate::manifest::products() {
            assert!(usage.contains(product), "{usage}");
            assert!(bare.contains(product), "{bare}");
        }
    }

    #[test]
    fn a_bare_box_runs_the_agent_without_a_role() {
        assert_eq!(
            parse_box_args(&[]),
            Ok(BoxArgs {
                role: None,
                id: None,
                new: false,
                alias: None,
                command: None,
                env: Vec::new(),
                credentials: None,
                run: None,
            })
        );
    }

    #[test]
    fn a_role_and_a_command_can_be_combined() {
        assert_eq!(
            parse_box_args(&strings(&["--role", "architect", "--", "sh"])),
            Ok(BoxArgs {
                role: Some("architect".to_owned()),
                id: None,
                new: false,
                alias: None,
                command: Some(strings(&["sh"])),
                env: Vec::new(),
                credentials: None,
                run: None,
            })
        );
        assert_eq!(
            parse_box_args(&strings(&["--role", "architect"])),
            Ok(BoxArgs {
                role: Some("architect".to_owned()),
                id: None,
                new: false,
                alias: None,
                command: None,
                env: Vec::new(),
                credentials: None,
                run: None,
            })
        );
    }

    #[test]
    fn box_refuses_a_bare_role_flag_an_empty_command_and_stray_words() {
        assert_eq!(
            parse_box_args(&strings(&["--role"])),
            Err(ParseError::RoleWithoutName)
        );
        assert_eq!(parse_box_args(&strings(&["--"])), Err(ParseError::BoxUsage));
        assert_eq!(parse_box_args(&strings(&["sh"])), Err(ParseError::BoxUsage));
    }

    /// A workspace holds as many boxes as you make. `--new` is how you
    /// make another; `--id` is how you go back to one.
    #[test]
    fn a_box_can_be_asked_for_as_another_one_or_named_outright() {
        assert!(parse_box_args(&strings(&["--new"])).expect("valid").new);
        assert_eq!(
            parse_box_args(&strings(&["--id", "0123456789ab"]))
                .expect("valid")
                .id,
            Some("0123456789ab".to_owned())
        );
    }

    #[test]
    fn a_box_takes_the_product_by_name() {
        assert_eq!(
            parse_box_args(&strings(&["--run", "grok"]))
                .expect("valid")
                .run,
            Some("grok".to_owned())
        );
        assert_eq!(
            parse_box_args(&strings(&["--run"])),
            Err(ParseError::RunWithoutName)
        );
    }

    /// `--credentials` names one of the three answers and refuses
    /// anything else, so a typo cannot fall back to sharing a login.
    #[test]
    fn a_box_takes_its_login_mode_by_name() {
        for (spelled, wanted) in [
            ("none", crate::manifest::Credentials::None),
            ("copy", crate::manifest::Credentials::Copy),
            ("share", crate::manifest::Credentials::Share),
        ] {
            assert_eq!(
                parse_box_args(&strings(&["--credentials", spelled])).map(|args| args.credentials),
                Ok(Some(wanted))
            );
        }
        assert_eq!(
            parse_box_args(&strings(&[])).map(|args| args.credentials),
            Ok(None)
        );
        assert_eq!(
            parse_box_args(&strings(&["--credentials"])),
            Err(ParseError::CredentialsWithoutMode)
        );
        assert_eq!(
            parse_box_args(&strings(&["--credentials", "borrow"])),
            Err(ParseError::CredentialsNotAMode("borrow".to_owned()))
        );
    }

    /// Opposite instructions. Guessing which was meant would silently
    /// start the wrong box — a whole other history and toolchain.
    #[test]
    fn asking_for_another_box_and_naming_one_together_is_refused() {
        assert_eq!(
            parse_box_args(&strings(&["--new", "--id", "0123456789ab"])),
            Err(ParseError::NewAndId)
        );
    }

    /// `--id` takes an id or the name you gave a box. Which it is comes
    /// from the string, and only the store can say whether either names
    /// anything — so nothing is judged here beyond the flag being given
    /// a value at all.
    #[test]
    fn naming_a_box_takes_an_id_or_an_alias() {
        for wanted in ["0123456789ab", "api"] {
            assert_eq!(
                parse_box_args(&strings(&["--id", wanted])).map(|args| args.id),
                Ok(Some(wanted.to_owned()))
            );
        }
        assert_eq!(
            parse_box_args(&strings(&["--id"])),
            Err(ParseError::IdWithoutValue)
        );
    }

    /// A name a person can type instead of twelve hex characters. Refused
    /// where it is set if it could be read as an id, because then
    /// `attach <that>` would name two things.
    #[test]
    fn a_box_can_be_given_a_name_that_is_not_an_id() {
        assert_eq!(
            parse_box_args(&strings(&["--new", "--as", "api"])).map(|args| args.alias),
            Ok(Some("api".to_owned()))
        );
        assert_eq!(
            parse_box_args(&strings(&["--as", "0123456789ab"])),
            Err(ParseError::UnusableAlias("0123456789ab".to_owned()))
        );
        assert_eq!(
            parse_box_args(&strings(&["--as", "a/b"])),
            Err(ParseError::UnusableAlias("a/b".to_owned()))
        );
        assert_eq!(
            parse_box_args(&strings(&["--as"])),
            Err(ParseError::AliasWithoutName)
        );
    }

    /// `--env NAME` carries the host's value without spelling it, so a
    /// secret stays out of shell history; `--env NAME=VALUE` spells it.
    #[test]
    fn box_and_attach_declare_variables_by_name_or_by_value() {
        assert_eq!(
            parse_box_args(&strings(&[
                "--env",
                "SENTRY_TOKEN",
                "--env",
                "PGDATABASE=geohod"
            ]))
            .map(|args| args.env),
            Ok(vec![
                EnvArg {
                    name: "SENTRY_TOKEN".to_owned(),
                    value: None
                },
                EnvArg {
                    name: "PGDATABASE".to_owned(),
                    value: Some("geohod".to_owned())
                },
            ])
        );
        assert_eq!(
            parse_attach_args(&strings(&["api", "--env", "PGUSER=root"])).map(|args| args.env),
            Ok(vec![EnvArg {
                name: "PGUSER".to_owned(),
                value: Some("root".to_owned())
            }])
        );
    }

    #[test]
    fn a_variable_must_be_named_and_named_like_one() {
        assert_eq!(
            parse_box_args(&strings(&["--env"])),
            Err(ParseError::EnvWithoutName)
        );
        for wrong in ["=x", "1BAD=x", "A-B", ""] {
            assert_eq!(
                parse_box_args(&strings(&["--env", wrong])),
                Err(ParseError::UnusableEnvName(
                    wrong.split('=').next().unwrap_or_default().to_owned()
                )),
                "{wrong}"
            );
        }
    }

    #[test]
    fn ps_lists_the_running_boxes_every_kept_one_or_shows_one() {
        assert_eq!(parse_ps_args(&[]), Ok(PsArgs::Running));
        assert_eq!(parse_ps_args(&strings(&["--all"])), Ok(PsArgs::All));
        assert_eq!(parse_ps_args(&strings(&["-a"])), Ok(PsArgs::All));
        assert_eq!(
            parse_ps_args(&strings(&["api"])),
            Ok(PsArgs::One("api".to_owned()))
        );
        for wrong in [&["--every"][..], &["api", "web"], &["--all", "api"]] {
            assert_eq!(parse_ps_args(&strings(wrong)), Err(ParseError::PsUsage));
        }
    }

    #[test]
    fn attach_with_only_an_id_opens_a_shell() {
        assert_eq!(
            parse_attach_args(&strings(&["0123456789ab"])),
            Ok(AttachArgs {
                id: "0123456789ab".to_owned(),
                command: strings(&["/bin/sh"]),
                env: Vec::new(),
            })
        );
    }

    #[test]
    fn attach_takes_a_command_after_the_separator() {
        assert_eq!(
            parse_attach_args(&strings(&["0123456789ab", "--", "claude", "-r"])),
            Ok(AttachArgs {
                id: "0123456789ab".to_owned(),
                command: strings(&["claude", "-r"]),
                env: Vec::new(),
            })
        );
    }

    /// `attach` takes the same two forms everything else does, so a word
    /// is an alias to be looked up rather than a typo to refuse here.
    #[test]
    fn attach_takes_an_alias_and_refuses_an_empty_command() {
        assert_eq!(
            parse_attach_args(&strings(&["api"])).map(|args| args.id),
            Ok("api".to_owned())
        );
        assert_eq!(
            parse_attach_args(&strings(&["0123456789ab", "--"])),
            Err(ParseError::AttachUsage)
        );
        assert_eq!(parse_attach_args(&[]), Err(ParseError::AttachUsage));
    }

    /// `rm` takes several, because clearing up after a day's work is the
    /// case it exists for and typing the command once per box is not it.
    #[test]
    fn rm_takes_one_box_or_several() {
        assert_eq!(
            parse_remove_args(&strings(&["0123456789ab"])).map(|args| args.ids),
            Ok(vec!["0123456789ab".to_owned()])
        );
        assert_eq!(
            parse_remove_args(&strings(&["api", "web"])).map(|args| args.ids),
            Ok(vec!["api".to_owned(), "web".to_owned()])
        );
        assert_eq!(parse_remove_args(&[]), Err(ParseError::RemoveUsage));
    }

    /// Resetting is per box on purpose: it throws away one agent's whole
    /// history, and a typo that did it to several at once is not a thing
    /// this command should be able to do.
    #[test]
    fn reset_takes_exactly_one_box() {
        assert_eq!(
            parse_reset_args(&strings(&["api"])).map(|args| args.id),
            Ok("api".to_owned())
        );
        assert_eq!(parse_reset_args(&[]), Err(ParseError::ResetUsage));
        assert_eq!(
            parse_reset_args(&strings(&["api", "web"])),
            Err(ParseError::ResetUsage)
        );
    }

    #[test]
    fn rename_takes_the_box_then_its_new_name() {
        let parsed = parse_rename_args(&strings(&["0123456789ab", "api"])).expect("parses");
        assert_eq!(parsed.id, "0123456789ab");
        assert_eq!(parsed.alias, "api");
        assert_eq!(
            parse_rename_args(&strings(&["api"])),
            Err(ParseError::RenameUsage)
        );
    }

    /// The same rule `--as` is held to, in the same words: one place
    /// decides what may name a box, so the two spellings cannot drift.
    #[test]
    fn rename_refuses_a_name_that_could_be_an_id() {
        assert_eq!(
            parse_rename_args(&strings(&["api", "0123456789ab"])),
            Err(ParseError::UnusableAlias("0123456789ab".to_owned()))
        );
    }

    #[test]
    fn gc_looks_by_default_and_deletes_when_told_to() {
        assert_eq!(
            parse_gc_args(&[]),
            Ok(crate::gc::Sweep {
                delete: false,
                unreferenced: false
            })
        );
        assert_eq!(
            parse_gc_args(&strings(&["--delete"])),
            Ok(crate::gc::Sweep {
                delete: true,
                unreferenced: false
            })
        );
        assert_eq!(
            parse_gc_args(&strings(&["--delete", "--unreferenced"])),
            Ok(crate::gc::Sweep {
                delete: true,
                unreferenced: true
            })
        );
    }

    /// `--unreferenced` widens what `--delete` takes. On its own it would
    /// widen nothing, so it is a typo for `--delete --unreferenced` and
    /// is said to be one rather than quietly doing nothing.
    #[test]
    fn gc_refuses_unreferenced_without_delete() {
        assert_eq!(
            parse_gc_args(&strings(&["--unreferenced"])),
            Err(ParseError::GcUsage)
        );
    }

    #[test]
    fn child_exit_code_passes_through() {
        assert_eq!(exit_code(WaitOutcome::Exited(0)), 0);
        assert_eq!(exit_code(WaitOutcome::Exited(7)), 7);
    }

    #[test]
    fn signal_death_becomes_128_plus_signal() {
        assert_eq!(exit_code(WaitOutcome::Signaled(9)), 137);
        assert_eq!(exit_code(WaitOutcome::Signaled(15)), 143);
    }
}
