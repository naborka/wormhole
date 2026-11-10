//! The entry a running box leaves so it can be found: `boxes/<pid>/box.toml`.
//! The binary does the reading, writing and pid-liveness checks.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// `pid` is the `wormhole box` process, which owns the entry and removes it on exit.
/// Unknown keys are ignored on purpose: refusing one would make a box started by
/// another version unlistable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub pid: u32,
    #[serde(default)]
    pub box_id: String,
    /// Absent in an entry from an older wormhole: [`Entry::key`] rebuilds it.
    #[serde(default)]
    pub key: Option<String>,
    pub workspace: PathBuf,
    pub image: String,
    #[serde(default)]
    pub agent: Option<String>,
    /// The manifest's `name`, when it has one.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    /// Unix seconds when the box started.
    pub started_unix: u64,
}

impl Entry {
    #[must_use]
    pub fn key(&self) -> String {
        self.key
            .clone()
            .unwrap_or_else(|| crate::paths::box_key(&self.workspace, &self.box_id))
    }
}

pub fn to_toml(entry: &Entry) -> Result<String, String> {
    toml::to_string(entry).map_err(|e| format!("cannot serialize box entry: {e}"))
}

pub fn parse(text: &str) -> Result<Entry, String> {
    toml::from_str(text)
        .map(|mut entry: Entry| {
            // An older wormhole could write here what no one can type as an alias.
            entry.alias = entry
                .alias
                .filter(|alias| crate::home::is_usable_alias(alias));
            entry
        })
        .map_err(|e| format!("box.toml is not valid: {}", e.message()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            pid: 4242,
            box_id: "0123456789ab".to_owned(),
            key: None,
            workspace: PathBuf::from("/home/me/proj"),
            image: "/data/wormhole/images/abc".to_owned(),
            agent: Some("claude".to_owned()),
            name: Some("architect".to_owned()),
            alias: None,
            started_unix: 1000,
        }
    }

    #[test]
    fn an_entry_survives_the_round_trip() {
        let text = to_toml(&entry()).expect("serializes");
        assert_eq!(parse(&text), Ok(entry()));
    }

    #[test]
    fn a_corrupt_entry_is_an_error_not_a_panic() {
        assert!(parse("pid = \"not a number\"").is_err());
        assert!(parse("{").is_err());
    }

    #[test]
    fn an_entry_from_before_groups_were_removed_still_parses() {
        let mut text = to_toml(&entry()).expect("serializes");
        text.push_str("group = \"trio\"\n");
        assert_eq!(parse(&text), Ok(entry()));
    }
}
