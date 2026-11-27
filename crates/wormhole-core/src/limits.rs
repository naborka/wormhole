//! Resource limits on a box: what a manifest writes, as properties of the
//! systemd scope the box runs in. A scope, not a hand-made cgroup: a cgroup
//! passes limits to children only when it holds no process, and the one
//! wormhole runs in always holds wormhole.

use std::fmt;

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Cores as a decimal: `1.5` is one and a half cores of runtime. A share of time, not a pinning.
    #[serde(default)]
    pub cpu: Option<String>,
    /// Hard ceiling: `512M`, `2G` or plain bytes. Past it the box meets the OOM killer.
    #[serde(default)]
    pub memory: Option<String>,
    /// Processes and threads at once.
    #[serde(default)]
    pub pids: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitError {
    Cpu(String),
    Memory(String),
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LimitError::Cpu(value) => write!(
                f,
                "[limits] cpu wants a number of cores like \"1.5\", not {value:?}"
            ),
            LimitError::Memory(value) => write!(
                f,
                "[limits] memory wants a size like \"512M\" or \"2G\", not {value:?}"
            ),
        }
    }
}

impl std::error::Error for LimitError {}

impl Limits {
    /// One `systemd-run -p` property per limit. Empty: the box needs no scope.
    pub fn properties(&self) -> Result<Vec<String>, LimitError> {
        let mut properties = Vec::new();
        if let Some(cpu) = &self.cpu {
            properties.push(format!("CPUQuota={}%", percent(cpu)?));
        }
        if let Some(memory) = &self.memory {
            properties.push(format!("MemoryMax={}", bytes(memory)?));
        }
        if let Some(pids) = self.pids {
            properties.push(format!("TasksMax={pids}"));
        }
        Ok(properties)
    }
}

/// Whole percent of one core, as systemd reads it. At least 1: a limit that
/// rounds to nothing is no limit.
fn percent(cpu: &str) -> Result<u64, LimitError> {
    let refused = || LimitError::Cpu(cpu.to_owned());
    let cores: f64 = cpu.parse().map_err(|_| refused())?;
    let percent = (cores * 100.0).round();
    if !percent.is_finite() || cores <= 0.0 || percent > 1_000_000.0 {
        return Err(refused());
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked above: finite, positive, and far inside u64"
    )]
    Ok((percent as u64).max(1))
}

fn bytes(value: &str) -> Result<u64, LimitError> {
    let text = value.trim();
    let (digits, scale) = match text.chars().last() {
        Some('K' | 'k') => (&text[..text.len() - 1], 1024),
        Some('M' | 'm') => (&text[..text.len() - 1], 1024 * 1024),
        Some('G' | 'g') => (&text[..text.len() - 1], 1024 * 1024 * 1024),
        _ => (text, 1),
    };
    digits
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .and_then(|n| n.checked_mul(scale))
        .ok_or_else(|| LimitError::Memory(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(cpu: Option<&str>, memory: Option<&str>, pids: Option<u32>) -> Limits {
        Limits {
            cpu: cpu.map(str::to_owned),
            memory: memory.map(str::to_owned),
            pids,
        }
    }

    #[test]
    fn limits_become_scope_properties() {
        let cases: &[(&str, Limits, &[&str])] = &[
            (
                "a manifest that limits nothing asks for no scope",
                Limits::default(),
                &[],
            ),
            (
                "cores become a percent of one core",
                limits(Some("1.5"), None, None),
                &["CPUQuota=150%"],
            ),
            (
                "whole cores",
                limits(Some("4"), None, None),
                &["CPUQuota=400%"],
            ),
            (
                "a sliver of a core is still a limit",
                limits(Some("0.001"), None, None),
                &["CPUQuota=1%"],
            ),
            (
                "sizes are binary multiples",
                limits(None, Some("512M"), None),
                &["MemoryMax=536870912"],
            ),
            (
                "a lowercase unit",
                limits(None, Some("2g"), None),
                &["MemoryMax=2147483648"],
            ),
            (
                "kilobytes",
                limits(None, Some("64k"), None),
                &["MemoryMax=65536"],
            ),
            (
                "plain bytes with spaces around",
                limits(None, Some(" 1500 "), None),
                &["MemoryMax=1500"],
            ),
            (
                "all three limits are asked for together",
                limits(Some("2"), Some("1G"), Some(256)),
                &["CPUQuota=200%", "MemoryMax=1073741824", "TasksMax=256"],
            ),
        ];
        for (case, asked, expected) in cases {
            let expected: Vec<String> = expected.iter().map(|p| (*p).to_owned()).collect();
            assert_eq!(asked.properties(), Ok(expected), "{case}");
        }
    }

    #[test]
    fn a_limit_that_cannot_be_read_is_refused_naming_what_was_written() {
        for cpu in ["", "fast", "0", "-1", "NaN", "inf", "1e30"] {
            assert_eq!(
                limits(Some(cpu), None, None).properties(),
                Err(LimitError::Cpu(cpu.to_owned())),
                "{cpu:?}"
            );
        }
        for memory in ["", "lots", "0", "0M", "-1G", "99999999999G"] {
            assert_eq!(
                limits(None, Some(memory), None).properties(),
                Err(LimitError::Memory(memory.to_owned())),
                "{memory:?}"
            );
        }
    }
}
