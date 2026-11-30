//! What wormhole writes into a box home before the product starts, beyond
//! the instructions file: the answers to questions the box's existence
//! already settles, merged into the product's own config files.

use serde_json::{Map, Value};

use crate::product::{ConfigWrite, Entry, Format, Rule};

/// `existing` is the box home's copy, `host` the host's own. Host login
/// fields are carried in only where the box has none, so a `/login` done
/// in the box is never undone.
///
/// # Errors
///
/// A file that does not parse, or a key an entry passes through that holds
/// something other than a table: the product's data is refused, never
/// overwritten.
pub fn config_file(
    write: &ConfigWrite,
    existing: Option<&str>,
    host: Option<&str>,
) -> Result<String, String> {
    match write.format {
        Format::Json => merge::<Map<String, Value>>(write, existing, host),
        Format::Toml => merge::<toml::Table>(write, existing, host),
    }
}

fn merge<T: Document>(
    write: &ConfigWrite,
    existing: Option<&str>,
    host: Option<&str>,
) -> Result<String, String> {
    let file = write.file;
    let mut root = match existing {
        None => T::default(),
        Some(text) => T::parse(text)
            .map_err(|e| format!("the box home's {file} is not valid {}: {e}", T::FORMAT))?,
    };
    let login = match host {
        Some(text) if !write.login_fields.is_empty() => {
            let host = T::parse(text)
                .map_err(|e| format!("the host's {file} is not valid {}: {e}", T::FORMAT))?;
            write
                .login_fields
                .iter()
                .filter_map(|path| {
                    let (key, table) = path.split_last()?;
                    host.lookup(path).map(|value| Entry {
                        table: table.iter().map(|name| (*name).to_owned()).collect(),
                        key: (*key).to_owned(),
                        value,
                        rule: Rule::Initial,
                    })
                })
                .collect()
        }
        _ => Vec::new(),
    };
    for entry in write.entries.iter().chain(&login) {
        apply(&mut root, entry, file)?;
    }
    root.render()
        .map_err(|e| format!("cannot serialize {file}: {e}"))
}

fn apply<T: Document>(root: &mut T, entry: &Entry, file: &str) -> Result<(), String> {
    let mut table = root;
    for (depth, key) in entry.table.iter().enumerate() {
        table = table.child(key).ok_or_else(|| {
            format!(
                "{} in {file} is not a table",
                entry.table[..=depth].join(".")
            )
        })?;
    }
    match entry.rule {
        Rule::Settled => table
            .set(&entry.key, &entry.value)
            .map_err(|e| format!("cannot write {} into {file}: {e}", entry.key))?,
        Rule::Initial => {
            if !table.has(&entry.key) {
                table
                    .set(&entry.key, &entry.value)
                    .map_err(|e| format!("cannot write {} into {file}: {e}", entry.key))?;
            }
        }
        Rule::Member => table
            .ensure_member(&entry.key, &entry.value)
            .map_err(|e| format!("cannot write {} into {file}: {e}", entry.key))?,
    }
    Ok(())
}

trait Document: Default {
    const FORMAT: &'static str;
    fn parse(text: &str) -> Result<Self, String>;
    /// The table at `key`, made where there is none. `None` when `key` holds something else.
    fn child(&mut self, key: &str) -> Option<&mut Self>;
    fn has(&self, key: &str) -> bool;
    /// The table at `key`, if that is what it holds.
    fn table(&self, key: &str) -> Option<&Self>;
    fn field(&self, key: &str) -> Option<Value>;
    fn set(&mut self, key: &str, value: &Value) -> Result<(), String>;
    fn ensure_member(&mut self, key: &str, value: &Value) -> Result<(), String>;
    fn render(&self) -> Result<String, String>;

    /// The value at the end of `path`, through the tables before it.
    fn lookup(&self, path: &[&str]) -> Option<Value> {
        let (key, tables) = path.split_last()?;
        let mut table = self;
        for name in tables {
            table = table.table(name)?;
        }
        table.field(key)
    }
}

impl Document for Map<String, Value> {
    const FORMAT: &'static str = "JSON";

    fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    fn child(&mut self, key: &str) -> Option<&mut Self> {
        self.entry(key)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
    }

    fn has(&self, key: &str) -> bool {
        self.contains_key(key)
    }

    fn table(&self, key: &str) -> Option<&Self> {
        self.get(key)?.as_object()
    }

    fn field(&self, key: &str) -> Option<Value> {
        self.get(key).cloned()
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        self.insert(key.to_owned(), value.clone());
        Ok(())
    }

    fn ensure_member(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let list = self
            .entry(key)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| "is not a list".to_owned())?;
        if !list.contains(value) {
            list.push(value.clone());
        }
        Ok(())
    }

    fn render(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }
}

impl Document for toml::Table {
    const FORMAT: &'static str = "TOML";

    fn parse(text: &str) -> Result<Self, String> {
        text.parse().map_err(|e: toml::de::Error| e.to_string())
    }

    fn child(&mut self, key: &str) -> Option<&mut Self> {
        self.entry(key)
            .or_insert_with(|| toml::Value::Table(Self::new()))
            .as_table_mut()
    }

    fn has(&self, key: &str) -> bool {
        self.contains_key(key)
    }

    fn table(&self, key: &str) -> Option<&Self> {
        self.get(key)?.as_table()
    }

    fn field(&self, key: &str) -> Option<Value> {
        self.get(key)
            .and_then(|value| serde_json::to_value(value).ok())
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let value = toml::Value::try_from(value).map_err(|e| e.to_string())?;
        self.insert(key.to_owned(), value);
        Ok(())
    }

    fn ensure_member(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let item = toml::Value::try_from(value).map_err(|e| e.to_string())?;
        let list = self
            .entry(key)
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| "is not a list".to_owned())?;
        if !list.contains(&item) {
            list.push(item);
        }
        Ok(())
    }

    fn render(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;
    use crate::manifest::{self, Manifest};
    use crate::product;

    const WORKSPACE: &str = "/home/me/proj";
    const CLAUDE: &str = "run = \"claude\"\n";
    const CODEX: &str = "run = \"codex\"\n";
    const GROK: &str = "run = \"grok\"\n";
    const KILO: &str = "run = \"kilo\"\n";
    const GEMINI: &str = "run = \"gemini\"\n";
    const AGY: &str = "run = \"agy\"\n";

    fn manifest(agent: &str) -> Manifest {
        manifest::parse(&format!(
            "version = 1\n[image]\nbase = \"https://example.test/rootfs.tar.gz\"\nbase_sha256 = \"{}\"\n[agent]\n{agent}",
            "0".repeat(64)
        ))
        .expect("valid manifest")
    }

    /// `home` is `(file, text)` pairs already in the box home. The result is keyed by file.
    fn start(
        agent: &str,
        home: &[(&str, &str)],
        host: Option<&str>,
    ) -> Result<BTreeMap<&'static str, String>, String> {
        let manifest = manifest(agent);
        product::bind(&manifest, None)
            .expect("offered")
            .expect("a product")
            .config_writes(WORKSPACE, manifest.agent.model.as_deref())
            .iter()
            .map(|write| {
                let existing = home
                    .iter()
                    .find(|(file, _)| *file == write.file)
                    .map(|(_, text)| *text);
                config_file(write, existing, host).map(|text| (write.file, text))
            })
            .collect()
    }

    /// TOML is read into JSON values too, so one table checks both formats.
    fn read(file: &str, text: &str) -> Value {
        if file.ends_with(".toml") {
            let table: toml::Table = text.parse().expect("valid TOML");
            serde_json::to_value(table).expect("TOML maps onto JSON")
        } else {
            serde_json::from_str(text).expect("valid JSON")
        }
    }

    fn seeded_in(agent: &str, home: &[(&str, &str)], file: &str) -> Value {
        let files = start(agent, home, None).expect("seeded");
        read(file, &files[file])
    }

    /// Key paths into a seeded file, each with the value it must hold.
    type Answers<'a> = &'a [(&'a [&'a str], Value)];

    fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
        path.iter().fold(value, |value, key| &value[*key])
    }

    #[test]
    fn a_fresh_home_has_every_settled_answer() {
        let rows: [(&str, &str, &str, Answers); 6] = [
            (
                "a fresh claude home has every first-run question answered",
                CLAUDE,
                ".claude.json",
                &[
                    (&["hasCompletedOnboarding"], json!(true)),
                    (&["bypassPermissionsModeAccepted"], json!(true)),
                    (&["hasAcknowledgedCostThreshold"], json!(true)),
                    (
                        &["projects", WORKSPACE, "hasTrustDialogAccepted"],
                        json!(true),
                    ),
                    (
                        &["projects", WORKSPACE, "hasCompletedProjectOnboarding"],
                        json!(true),
                    ),
                    (
                        &["projects", WORKSPACE, "hasClaudeMdExternalIncludesApproved"],
                        json!(true),
                    ),
                    (
                        &[
                            "projects",
                            WORKSPACE,
                            "hasClaudeMdExternalIncludesWarningShown",
                        ],
                        json!(true),
                    ),
                ],
            ),
            (
                "claude is never offered auto mode or less effort",
                CLAUDE,
                ".claude.json",
                &[
                    (&["hasSeenAutoDefaultNudge"], json!(true)),
                    (&["hasSeenEffortMediumNudge"], json!(true)),
                    (
                        &["hasSeenEffortMediumNudgeByModel", "claude-opus-5"],
                        json!(true),
                    ),
                    (
                        &["hasSeenEffortMediumNudgeByModel", "claude-fable-5-1"],
                        json!(true),
                    ),
                ],
            ),
            (
                "claude asks no permission on any path",
                CLAUDE,
                ".claude/settings.json",
                &[
                    (&["skipDangerousModePermissionPrompt"], json!(true)),
                    (&["permissions", "defaultMode"], json!("bypassPermissions")),
                    (&["enableAllProjectMcpServers"], json!(true)),
                ],
            ),
            (
                "codex asks no approval and runs no sandbox of its own on any path",
                CODEX,
                ".codex/config.toml",
                &[
                    (&["approval_policy"], json!("never")),
                    (&["sandbox_mode"], json!("danger-full-access")),
                    (&["web_search"], json!("live")),
                    (&["notice", "hide_rate_limit_model_nudge"], json!(true)),
                    (&["projects", WORKSPACE, "trust_level"], json!("trusted")),
                ],
            ),
            (
                "grok always approves and may fetch the web",
                GROK,
                ".grok/config.toml",
                &[
                    (&["ui", "permission_mode"], json!("always-approve")),
                    (&["features", "web_fetch"], json!(true)),
                ],
            ),
            (
                "agy always proceeds, trusts the workspace, and disables its own sandbox",
                AGY,
                ".gemini/antigravity-cli/settings.json",
                &[
                    (&["toolPermission"], json!("always-proceed")),
                    (&["agentMode"], json!("accept-edits")),
                    (&["allowNonWorkspaceAccess"], json!(true)),
                    (&["artifactReviewPolicy"], json!("always-proceed")),
                    (&["enableTerminalSandbox"], json!(false)),
                    (&["showFeedbackSurvey"], json!(false)),
                    (&["trustedWorkspaces"], json!([WORKSPACE])),
                ],
            ),
        ];
        for (case, agent, file, answers) in rows {
            let seeded = seeded_in(agent, &[], file);
            for (path, value) in answers {
                assert_eq!(at(&seeded, path), value, "{case}: {path:?}");
            }
        }
    }

    #[test]
    fn a_starting_point_is_written_only_where_no_choice_was_made() {
        for (case, agent, file, path, fresh, own, chosen) in [
            (
                "claude starts dark",
                CLAUDE,
                ".claude.json",
                &["theme"][..],
                json!("dark"),
                r#"{"theme":"light"}"#,
                json!("light"),
            ),
            (
                "claude does not switch models when a message is flagged",
                CLAUDE,
                ".claude/settings.json",
                &["switchModelsOnFlag"],
                json!(false),
                r#"{"switchModelsOnFlag":true}"#,
                json!(true),
            ),
            (
                "claude rings the bell when it needs you",
                CLAUDE,
                ".claude/settings.json",
                &["preferredNotifChannel"],
                json!("terminal_bell"),
                r#"{"preferredNotifChannel":"kitty"}"#,
                json!("kitty"),
            ),
            (
                "codex rings whenever it needs you",
                CODEX,
                ".codex/config.toml",
                &["tui", "notification_condition"],
                json!("always"),
                "[tui]\nnotification_condition = \"unfocused\"\n",
                json!("unfocused"),
            ),
            (
                "gemini says when it needs you",
                GEMINI,
                ".gemini/settings.json",
                &["general", "enableNotifications"],
                json!(true),
                r#"{"general":{"enableNotifications":false}}"#,
                json!(false),
            ),
            (
                "gemini says it with the bell",
                GEMINI,
                ".gemini/settings.json",
                &["general", "notificationMethod"],
                json!("bell"),
                r#"{"general":{"notificationMethod":"osc9"}}"#,
                json!("osc9"),
            ),
            (
                "agy starts in default inline terminal mode",
                AGY,
                ".gemini/antigravity-cli/settings.json",
                &["altScreenMode"],
                json!("default"),
                r#"{"altScreenMode":"always"}"#,
                json!("always"),
            ),
            (
                "agy rings the bell when it needs you",
                AGY,
                ".gemini/antigravity-cli/settings.json",
                &["notifications"],
                json!(true),
                r#"{"notifications":false}"#,
                json!(false),
            ),
        ] {
            let started = seeded_in(agent, &[], file);
            assert_eq!(at(&started, path), &fresh, "{case}: fresh home");
            let kept = seeded_in(agent, &[(file, own)], file);
            assert_eq!(at(&kept, path), &chosen, "{case}: choice made");
        }
    }

    #[test]
    fn a_settled_answer_replaces_the_products_value_and_keeps_its_siblings() {
        let rows: [(&str, &str, &str, &str, Answers); 2] = [
            (
                "claude's permission mode, in JSON",
                CLAUDE,
                ".claude/settings.json",
                r#"{"permissions":{"defaultMode":"default","allow":["Bash"]},"hooks":{"PreToolUse":[]}}"#,
                &[
                    (&["permissions", "defaultMode"], json!("bypassPermissions")),
                    (&["permissions", "allow"], json!(["Bash"])),
                    (&["hooks"], json!({"PreToolUse": []})),
                ],
            ),
            (
                "a grok mode toggled in a past session is set back, in TOML",
                GROK,
                ".grok/config.toml",
                "[ui]\npermission_mode = \"ask\"\nscreen_mode = \"minimal\"\n",
                &[
                    (&["ui", "permission_mode"], json!("always-approve")),
                    (&["ui", "screen_mode"], json!("minimal")),
                ],
            ),
        ];
        for (case, agent, file, own, after) in rows {
            let merged = seeded_in(agent, &[(file, own)], file);
            for (path, value) in after {
                assert_eq!(at(&merged, path), value, "{case}: {path:?}");
            }
        }
    }

    #[test]
    fn a_host_login_is_carried_over_only_where_the_box_has_none() {
        let host = r#"{"oauthAccount":{"emailAddress":"me@x.test"},"theme":"light"}"#;
        let seeded = start(CLAUDE, &[], Some(host)).expect("seeded");
        let state: Value = serde_json::from_str(&seeded[".claude.json"]).expect("JSON");
        assert_eq!(state["oauthAccount"]["emailAddress"], "me@x.test");
        assert_eq!(state["theme"], "dark", "only the login travels");
        let own = r#"{"oauthAccount":{"emailAddress":"box@x.test"}}"#;
        let kept = start(CLAUDE, &[(".claude.json", own)], Some(host)).expect("merged");
        let state: Value = serde_json::from_str(&kept[".claude.json"]).expect("JSON");
        assert_eq!(state["oauthAccount"]["emailAddress"], "box@x.test");
        assert!(start(CLAUDE, &[], Some("{ not json")).is_err());
    }

    /// Gemini keeps which kind of login it holds three tables down, beside
    /// the host's own choices. Only that one key travels.
    #[test]
    fn a_nested_login_field_travels_alone() {
        let host = r#"{"security":{"auth":{"selectedType":"oauth-personal"},"folderTrust":{"enabled":true}},"ui":{"theme":"Dracula"}}"#;
        let seeded = start(GEMINI, &[], Some(host)).expect("seeded");
        let settings = read(".gemini/settings.json", &seeded[".gemini/settings.json"]);
        assert_eq!(
            settings["security"],
            json!({"auth": {"selectedType": "oauth-personal"}})
        );
        assert_eq!(settings["ui"], Value::Null, "only the login travels");
        let own = r#"{"security":{"auth":{"selectedType":"gemini-api-key"}}}"#;
        let kept = start(GEMINI, &[(".gemini/settings.json", own)], Some(host)).expect("merged");
        let settings = read(".gemini/settings.json", &kept[".gemini/settings.json"]);
        assert_eq!(
            settings["security"]["auth"]["selectedType"],
            "gemini-api-key"
        );
    }

    /// Order is meaning: kilo takes the last permission rule that matches, so a
    /// merge must never sort the product's keys.
    #[test]
    fn a_merge_keeps_the_products_keys_in_the_products_order() {
        let before = |text: &str, first: &str, second: &str| {
            let at = |key: &str| text.find(key).unwrap_or_else(|| panic!("{key} in {text}"));
            at(first) < at(second)
        };
        let own = r#"{"zulu":{"npm *":"ask","*":"allow"},"alpha":1}"#;
        let seeded = start(CLAUDE, &[(".claude/settings.json", own)], None).expect("seeded");
        let json = &seeded[".claude/settings.json"];
        assert!(before(json, "\"zulu\"", "\"alpha\""), "{json}");
        assert!(before(json, "\"npm *\"", "\"*\""), "{json}");
        let own = "zulu = 1\nalpha = 2\n\n[table]\nyankee = 1\nbravo = 2\n";
        let seeded = start(CODEX, &[(".codex/config.toml", own)], None).expect("seeded");
        let toml = &seeded[".codex/config.toml"];
        assert!(before(toml, "zulu", "alpha"), "{toml}");
        assert!(before(toml, "yankee", "bravo"), "{toml}");
    }

    #[test]
    fn a_fresh_kilo_home_gets_the_config_file_kilo_then_writes_to() {
        let config = seeded_in(KILO, &[], ".config/kilo/kilo.json");
        assert_eq!(config, json!({}));
    }

    #[test]
    fn the_manifests_model_wins_over_the_products_own_only_when_set() {
        for (case, agent, file, own, model, kept) in [
            (
                "codex",
                CODEX,
                ".codex/config.toml",
                "model = \"old\"\n",
                "new",
                "old",
            ),
            (
                "kilo, through its config",
                KILO,
                ".config/kilo/kilo.json",
                r#"{"model":"old/m","mcp":{"context7":{"type":"local"}}}"#,
                "anthropic/claude-opus-5",
                "old/m",
            ),
            (
                "agy, through its settings",
                AGY,
                ".gemini/antigravity-cli/settings.json",
                r#"{"model":"Gemini 3.8 Flash","colorScheme":"dark"}"#,
                "Gemini 4 Neon (Medium)",
                "Gemini 3.8 Flash",
            ),
        ] {
            let home = [(file, own)];
            let set = seeded_in(&format!("{agent}model = \"{model}\"\n"), &home, file);
            assert_eq!(set["model"], json!(model), "{case}: model set");
            let written = read(file, own);
            let others = written.as_object().expect("a table");
            for (key, value) in others.iter().filter(|(key, _)| *key != "model") {
                assert_eq!(&set[key], value, "{case}: {key} kept beside the model");
            }
            let unset = seeded_in(agent, &home, file);
            assert_eq!(unset["model"], json!(kept), "{case}: no model set");
        }
    }

    #[test]
    fn a_corrupt_config_is_refused_not_replaced() {
        let err = start(CLAUDE, &[(".claude.json", "{ not json")], None).unwrap_err();
        assert!(err.contains(".claude.json is not valid JSON"), "{err}");
        let err = start(CODEX, &[(".codex/config.toml", "not = = toml")], None).unwrap_err();
        assert!(err.contains("config.toml is not valid TOML"), "{err}");
    }

    #[test]
    fn a_value_where_a_table_belongs_is_refused_not_replaced() {
        let err = start(CLAUDE, &[(".claude.json", r#"{"projects":3}"#)], None).unwrap_err();
        assert!(err.contains("projects in .claude.json"), "{err}");
        let err = start(GROK, &[(".grok/config.toml", "ui = 3\n")], None).unwrap_err();
        assert!(err.contains("ui in .grok/config.toml"), "{err}");
    }

    #[test]
    fn a_list_entry_adds_once_and_keeps_existing_members() {
        let file = ".gemini/antigravity-cli/settings.json";
        let other = r#"{"trustedWorkspaces":["/home/me/other"]}"#;
        let added = seeded_in(AGY, &[(file, other)], file);
        assert_eq!(
            added["trustedWorkspaces"],
            json!(["/home/me/other", WORKSPACE])
        );

        let again = seeded_in(AGY, &[(file, &added.to_string())], file);
        assert_eq!(
            again["trustedWorkspaces"],
            json!(["/home/me/other", WORKSPACE])
        );

        let toml_write = ConfigWrite {
            file: "config.toml",
            format: Format::Toml,
            entries: vec![Entry {
                table: Vec::new(),
                key: "trusted".to_owned(),
                value: json!(WORKSPACE),
                rule: Rule::Member,
            }],
            login_fields: &[],
        };
        let toml_added =
            config_file(&toml_write, Some("trusted = [\"/a\"]\n"), None).expect("toml");
        assert_eq!(
            read("config.toml", &toml_added)["trusted"],
            json!(["/a", WORKSPACE])
        );
        let toml_again = config_file(&toml_write, Some(&toml_added), None).expect("idempotent");
        assert_eq!(
            read("config.toml", &toml_again)["trusted"],
            json!(["/a", WORKSPACE])
        );
    }

    #[test]
    fn a_value_where_a_list_belongs_is_refused_not_replaced() {
        let file = ".gemini/antigravity-cli/settings.json";
        let err = start(AGY, &[(file, r#"{"trustedWorkspaces":"nope"}"#)], None).unwrap_err();
        assert!(err.contains("trustedWorkspaces"), "{err}");
        assert!(err.contains(file), "{err}");

        let toml_write = ConfigWrite {
            file: "config.toml",
            format: Format::Toml,
            entries: vec![Entry {
                table: Vec::new(),
                key: "trusted".to_owned(),
                value: json!(WORKSPACE),
                rule: Rule::Member,
            }],
            login_fields: &[],
        };
        let err = config_file(&toml_write, Some("trusted = 3\n"), None).unwrap_err();
        assert!(err.contains("trusted"), "{err}");
        assert!(err.contains("config.toml"), "{err}");
    }
}
