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

/// `init.pid`: PID 1's host pid and its start time, in clock ticks since
/// boot. A pid is reused once its process ends; the pair is not.
pub fn init_line(pid: u32, started: u64) -> String {
    format!("{pid} {started}\n")
}

pub fn parse_init(text: &str) -> Option<(u32, u64)> {
    let (pid, started) = text.trim().split_once(' ')?;
    Some((pid.parse().ok()?, started.parse().ok()?))
}

/// Field 22 of `/proc/<pid>/stat`, counted from the last `)`: the name
/// before it may hold spaces and parentheses.
pub fn start_time(stat: &str) -> Option<u64> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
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
    fn an_init_is_its_pid_and_its_start_time() {
        assert_eq!(parse_init(&init_line(42, 9001)), Some((42, 9001)));
        // A pid alone cannot tell the box's init from a process that took its pid.
        assert_eq!(parse_init("42\n"), None);
    }

    #[test]
    fn the_start_time_is_read_past_a_name_with_spaces_and_parentheses() {
        let stat = "42 (a (b) c) S 1 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 9001 1000 50\n";
        assert_eq!(start_time(stat), Some(9001));
        assert_eq!(start_time("42 (cut"), None);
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
