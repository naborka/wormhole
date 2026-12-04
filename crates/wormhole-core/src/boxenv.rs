//! One body for what a box's environment is. `resolve` computes the baked
//! env at start from the manifest, the `--env` flags, the host and the
//! store. `refresh` recomputes an attach session's view: the attacher's
//! host value wins where set, the baked one survives, `fixed` never moves.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::manifest::EnvVar;
use crate::run::EnvArg;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// The manifest owns the value; nothing overrides it.
    Fixed,
    /// A `--env NAME=VALUE` flag.
    Cli,
    Host,
    /// The host-side secret store.
    Store,
    Default,
    /// Declared, but no source had a value.
    Unset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Var {
    pub value: String,
    pub source: Source,
    #[serde(default)]
    pub secret: bool,
}

impl Var {
    fn is_set(&self) -> bool {
        !self.value.is_empty()
    }
}

pub type BakedEnv = BTreeMap<String, Var>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Name of a variable the attacher's host had another value for.
    Refreshed(String),
    /// Name of a variable a `--env` flag set or added.
    Set(String),
}

/// An empty value is no value. Start and attach both read the host through this.
fn carried(host: &BTreeMap<String, String>, name: &str) -> Option<String> {
    host.get(name).filter(|v| !v.is_empty()).cloned()
}

/// What one `--env` flag gives a variable: a spelled value is the flag's
/// own, a bare name carries the host's. One body for a start and an
/// attach.
fn flagged(arg: &EnvArg, host: &BTreeMap<String, String>) -> Option<(String, Source)> {
    match &arg.value {
        Some(value) => Some((value.clone(), Source::Cli)),
        None => carried(host, &arg.name).map(|value| (value, Source::Host)),
    }
}

/// The flag that counts for each name: the last one typed.
fn last_flags(cli: &[EnvArg]) -> BTreeMap<&str, &EnvArg> {
    cli.iter().map(|arg| (arg.name.as_str(), arg)).collect()
}

/// Precedence: `fixed`, then `--env`, then the host, then the store, then `default`.
/// A kept value that could not be kept today counts as none.
#[must_use]
pub fn resolve(
    declared: &BTreeMap<String, EnvVar>,
    cli: &[EnvArg],
    host: &BTreeMap<String, String>,
    store: &BTreeMap<String, String>,
) -> BakedEnv {
    let unset = || (String::new(), Source::Unset);
    let flags = last_flags(cli);
    let mut env: BakedEnv = declared
        .iter()
        .map(|(name, var)| {
            let (value, source) = if let Some(fixed) = &var.fixed {
                (fixed.clone(), Source::Fixed)
            } else if let Some(arg) = flags.get(name.as_str()) {
                flagged(arg, host).unwrap_or_else(unset)
            } else if let Some(value) = carried(host, name) {
                (value, Source::Host)
            } else if let Some(value) =
                carried(store, name).filter(|value| crate::secrets::refusal(value).is_none())
            {
                (value, Source::Store)
            } else if var.default.is_empty() {
                unset()
            } else {
                (var.default.clone(), Source::Default)
            };
            (
                name.clone(),
                Var {
                    // Asked or kept, a value is a credential.
                    secret: var.ask || source == Source::Store,
                    value,
                    source,
                },
            )
        })
        .collect();
    for (name, arg) in flags {
        if declared.contains_key(name) {
            continue;
        }
        let (value, source) = flagged(arg, host).unwrap_or_else(unset);
        env.insert(
            name.to_owned(),
            Var {
                value,
                source,
                secret: false,
            },
        );
    }
    env
}

#[must_use]
pub fn refresh(
    baked: &BakedEnv,
    cli: &[EnvArg],
    host: &BTreeMap<String, String>,
) -> (BakedEnv, Vec<Change>) {
    let mut env = baked.clone();
    let mut changes = Vec::new();
    for arg in last_flags(cli).into_values() {
        let Some((value, source)) = flagged(arg, host) else {
            continue;
        };
        match env.entry(arg.name.clone()) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let var = entry.get_mut();
                if var.source == Source::Fixed || var.value == value {
                    continue;
                }
                var.value = value;
                var.source = source;
                changes.push(Change::Set(arg.name.clone()));
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Var {
                    value,
                    source,
                    secret: false,
                });
                changes.push(Change::Set(arg.name.clone()));
            }
        }
    }
    let touched: std::collections::BTreeSet<&str> =
        cli.iter().map(|arg| arg.name.as_str()).collect();
    for (name, var) in &mut env {
        if var.source == Source::Fixed || touched.contains(name.as_str()) {
            continue;
        }
        if let Some(value) = carried(host, name)
            && value != var.value
        {
            var.value = value;
            var.source = Source::Host;
            changes.push(Change::Refreshed(name.clone()));
        }
    }
    (env, changes)
}

/// Bare `--env NAME` flags left with no value from any source, for the caller to refuse.
#[must_use]
pub fn unfilled_cli<'a>(cli: &'a [EnvArg], env: &BakedEnv) -> Vec<&'a str> {
    cli.iter()
        .filter(|arg| arg.value.is_none())
        .filter(|arg| !env.get(&arg.name).is_some_and(Var::is_set))
        .map(|arg| arg.name.as_str())
        .collect()
}

#[must_use]
pub fn to_ask<'a>(declared: &'a BTreeMap<String, EnvVar>, env: &BakedEnv) -> Vec<&'a str> {
    declared
        .iter()
        .filter(|(_, var)| var.ask)
        .filter(|(name, _)| !env.get(*name).is_some_and(Var::is_set))
        .map(|(name, _)| name.as_str())
        .collect()
}

#[must_use]
pub fn to_env(env: &BakedEnv) -> BTreeMap<String, String> {
    env.iter()
        .map(|(name, var)| (name.clone(), var.value.clone()))
        .collect()
}

pub fn to_toml(env: &BakedEnv) -> Result<String, String> {
    toml::to_string(env).map_err(|e| format!("cannot serialize the box env: {e}"))
}

pub fn parse(text: &str) -> Result<BakedEnv, String> {
    toml::from_str(text).map_err(|e| format!("the box's env.toml is not valid: {}", e.message()))
}

/// A secret's name may be printed; its value may not, anywhere.
fn shown(var: &Var) -> &str {
    if !var.is_set() {
        "-"
    } else if var.secret {
        "••••"
    } else {
        &var.value
    }
}

fn mark(name: &str, var: &Var) -> String {
    if var.secret {
        format!("{name}•")
    } else {
        name.to_owned()
    }
}

#[must_use]
pub fn start_line(env: &BakedEnv) -> Option<String> {
    if env.is_empty() {
        return None;
    }
    let set: Vec<String> = env
        .iter()
        .filter(|(_, var)| var.is_set())
        .map(|(name, var)| mark(name, var))
        .collect();
    let unset: Vec<String> = env
        .iter()
        .filter(|(_, var)| !var.is_set())
        .map(|(name, _)| name.clone())
        .collect();
    let mut line = String::from("env:");
    if !set.is_empty() {
        let _ = write!(line, " {} set ({})", set.len(), set.join(", "));
    }
    if !unset.is_empty() {
        if !set.is_empty() {
            line.push(',');
        }
        let _ = write!(line, " {} unset ({})", unset.len(), unset.join(", "));
    }
    Some(line)
}

#[must_use]
pub fn diff_line(changes: &[Change]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let parts: Vec<String> = changes
        .iter()
        .map(|change| match change {
            Change::Refreshed(name) => format!("{name} refreshed from host"),
            Change::Set(name) => format!("{name} set"),
        })
        .collect();
    Some(format!("env: {}", parts.join(", ")))
}

#[must_use]
pub fn table(env: &BakedEnv) -> String {
    if env.is_empty() {
        return "no variables declared\n".to_owned();
    }
    let mut rows = vec![
        ["NAME", "VALUE", "SOURCE", "REFRESH"]
            .map(str::to_owned)
            .to_vec(),
    ];
    for (name, var) in env {
        let source = match var.source {
            Source::Fixed => "fixed",
            Source::Cli => "cli",
            Source::Host => "host",
            Source::Default => "default",
            Source::Store => "store",
            Source::Unset => "unset",
        };
        let refresh = if var.source == Source::Fixed {
            "never"
        } else {
            "on attach"
        };
        rows.push(vec![
            name.clone(),
            shown(var).to_owned(),
            source.to_owned(),
            refresh.to_owned(),
        ]);
    }
    crate::table::render(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(vars: &[(&str, EnvVar)]) -> BTreeMap<String, EnvVar> {
        vars.iter()
            .map(|(name, var)| ((*name).to_owned(), var.clone()))
            .collect()
    }

    fn plain() -> EnvVar {
        EnvVar {
            default: String::new(),
            fixed: None,
            ask: false,
        }
    }

    fn bake(
        declared: &BTreeMap<String, EnvVar>,
        cli: &[EnvArg],
        host: &BTreeMap<String, String>,
    ) -> BakedEnv {
        resolve(declared, cli, host, &BTreeMap::new())
    }

    fn host(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn named(name: &str) -> EnvArg {
        EnvArg {
            name: name.to_owned(),
            value: None,
        }
    }

    fn spelled(name: &str, value: &str) -> EnvArg {
        EnvArg {
            name: name.to_owned(),
            value: Some(value.to_owned()),
        }
    }

    #[test]
    fn fixed_beats_cli_beats_host_beats_default() {
        let vars = declared(&[
            (
                "SHELL",
                EnvVar {
                    fixed: Some("/bin/bash".to_owned()),
                    ..plain()
                },
            ),
            ("A", plain()),
            ("B", plain()),
            (
                "C",
                EnvVar {
                    default: "fallback".to_owned(),
                    ..plain()
                },
            ),
        ]);
        let env = bake(
            &vars,
            &[spelled("SHELL", "/bin/zsh"), spelled("A", "cli")],
            &host(&[("SHELL", "/bin/fish"), ("A", "host"), ("B", "host")]),
        );
        assert_eq!(env["SHELL"].value, "/bin/bash");
        assert_eq!(env["SHELL"].source, Source::Fixed);
        assert_eq!(env["A"].value, "cli");
        assert_eq!(env["A"].source, Source::Cli);
        assert_eq!(env["B"].value, "host");
        assert_eq!(env["B"].source, Source::Host);
        assert_eq!(env["C"].value, "fallback");
        assert_eq!(env["C"].source, Source::Default);
    }

    #[test]
    fn a_flag_means_the_same_at_a_start_and_on_an_attach() {
        let flags = [named("BARE"), spelled("SPELLED", "x")];
        let on_host = host(&[("BARE", "carried")]);
        let started = bake(&declared(&[]), &flags, &on_host);
        let (attached, _) = refresh(&bake(&declared(&[]), &[], &host(&[])), &flags, &on_host);
        assert_eq!(started, attached);
        assert_eq!(started["BARE"].value, "carried");
        assert_eq!(started["BARE"].source, Source::Host);
        assert_eq!(started["SPELLED"].source, Source::Cli);
    }

    #[test]
    fn the_last_of_a_repeated_flag_wins_declared_or_not_start_or_attach() {
        let flags = [spelled("A", "1"), spelled("A", "2")];
        for vars in [declared(&[]), declared(&[("A", plain())])] {
            let started = bake(&vars, &flags, &host(&[]));
            assert_eq!(started["A"].value, "2");
            let (attached, _) = refresh(&bake(&vars, &[], &host(&[])), &flags, &host(&[]));
            assert_eq!(attached["A"].value, "2");
        }
    }

    #[test]
    fn the_store_fills_what_the_host_does_not() {
        let vars = declared(&[("A", plain()), ("B", plain()), ("C", plain())]);
        let env = resolve(
            &vars,
            &[],
            &host(&[("A", "host")]),
            &host(&[("A", "stored"), ("B", "stored"), ("C", "")]),
        );
        assert_eq!(env["A"].value, "host");
        assert_eq!(env["A"].source, Source::Host);
        assert_eq!(env["B"].value, "stored");
        assert_eq!(env["B"].source, Source::Store);
        assert_eq!(env["C"].source, Source::Unset);
    }

    /// Kept before a refused answer could be told apart: Esc pressed three
    /// times at the question. No box gets it, and the start asks again.
    #[test]
    fn a_kept_value_that_holds_a_key_press_is_no_value() {
        let vars = declared(&[(
            "KEY",
            EnvVar {
                ask: true,
                ..plain()
            },
        )]);
        let env = resolve(&vars, &[], &host(&[]), &host(&[("KEY", "\x1b\x1b\x1b")]));
        assert_eq!(env["KEY"].source, Source::Unset);
        assert_eq!(to_ask(&vars, &env), vec!["KEY"]);
    }

    #[test]
    fn to_ask_lists_only_asked_names_still_unset() {
        let vars = declared(&[
            (
                "FILLED",
                EnvVar {
                    ask: true,
                    ..plain()
                },
            ),
            (
                "MISSING",
                EnvVar {
                    ask: true,
                    ..plain()
                },
            ),
            ("PLAIN", plain()),
        ]);
        let env = resolve(&vars, &[], &host(&[("FILLED", "v")]), &host(&[]));
        assert_eq!(to_ask(&vars, &env), vec!["MISSING"]);
    }

    #[test]
    fn an_empty_host_value_is_no_value() {
        let env = bake(&declared(&[("A", plain())]), &[], &host(&[("A", "")]));
        assert_eq!(env["A"].source, Source::Unset);
    }

    #[test]
    fn the_baked_env_survives_the_toml_round_trip() {
        let env = bake(
            &declared(&[(
                "KEY",
                EnvVar {
                    ask: true,
                    ..plain()
                },
            )]),
            &[spelled("EXTRA", "x")],
            &host(&[("KEY", "hush")]),
        );
        let text = to_toml(&env).expect("serializes");
        assert_eq!(parse(&text).expect("parses"), env);
    }

    #[test]
    fn refresh_takes_the_hosts_word_only_where_it_has_one() {
        let baked = bake(
            &declared(&[
                (
                    "SHELL",
                    EnvVar {
                        fixed: Some("/bin/bash".to_owned()),
                        ..plain()
                    },
                ),
                ("TOKEN", plain()),
                ("KEEP", plain()),
            ]),
            &[],
            &host(&[("TOKEN", "old"), ("KEEP", "kept"), ("SHELL", "/bin/zsh")]),
        );
        let (env, changes) = refresh(&baked, &[], &host(&[("TOKEN", "new"), ("SHELL", "/x")]));
        assert_eq!(env["TOKEN"].value, "new");
        assert_eq!(env["KEEP"].value, "kept");
        assert_eq!(env["SHELL"].value, "/bin/bash");
        assert_eq!(changes, vec![Change::Refreshed("TOKEN".to_owned())]);
    }

    #[test]
    fn refresh_applies_cli_flags_and_reports_them() {
        let baked = bake(&declared(&[("A", plain())]), &[], &host(&[("A", "1")]));
        let (env, changes) = refresh(
            &baked,
            &[spelled("A", "2"), spelled("NEW", "n")],
            &host(&[]),
        );
        assert_eq!(env["A"].value, "2");
        assert_eq!(env["NEW"].value, "n");
        assert_eq!(
            changes,
            vec![Change::Set("A".to_owned()), Change::Set("NEW".to_owned())]
        );
    }

    #[test]
    fn an_unchanged_attach_says_nothing() {
        let baked = bake(&declared(&[("A", plain())]), &[], &host(&[("A", "1")]));
        let (env, changes) = refresh(&baked, &[], &host(&[("A", "1")]));
        assert_eq!(env, baked);
        assert_eq!(diff_line(&changes), None);
        // A flag that lands on the value already there is no change.
        let (env, changes) = refresh(&baked, &[named("A")], &host(&[("A", "1")]));
        assert_eq!(env, baked);
        assert_eq!(changes, Vec::<Change>::new());
    }

    #[test]
    fn a_bare_flag_is_unfilled_only_with_no_value_anywhere() {
        let baked = bake(
            &declared(&[("KEPT", plain())]),
            &[],
            &host(&[("KEPT", "v")]),
        );
        let (env, _) = refresh(&baked, &[named("KEPT"), named("GONE")], &host(&[]));
        assert_eq!(
            unfilled_cli(&[named("KEPT"), named("GONE")], &env),
            vec!["GONE"]
        );
    }

    #[test]
    fn a_secret_value_is_masked_everywhere() {
        let env = bake(
            &declared(&[(
                "KEY",
                EnvVar {
                    ask: true,
                    ..plain()
                },
            )]),
            &[],
            &host(&[("KEY", "hush")]),
        );
        let start = start_line(&env).expect("has variables");
        assert!(!start.contains("hush"), "{start}");
        assert!(start.contains("KEY•"), "{start}");
        let table = table(&env);
        assert!(!table.contains("hush"), "{table}");
        assert!(table.contains("••••"), "{table}");
    }

    /// `wormhole secret set` takes any declared name, asked or not.
    #[test]
    fn a_value_from_the_store_is_masked_even_when_never_asked() {
        let env = resolve(
            &declared(&[("TOKEN", plain())]),
            &[],
            &host(&[]),
            &host(&[("TOKEN", "hush")]),
        );
        assert!(env["TOKEN"].secret);
        let table = table(&env);
        assert!(!table.contains("hush"), "{table}");
    }

    #[test]
    fn the_start_line_counts_set_and_unset_apart() {
        let env = bake(
            &declared(&[("A", plain()), ("B", plain())]),
            &[],
            &host(&[("A", "1")]),
        );
        assert_eq!(
            start_line(&env).expect("has variables"),
            "env: 1 set (A), 1 unset (B)"
        );
        assert_eq!(start_line(&BakedEnv::new()), None);
    }
}
