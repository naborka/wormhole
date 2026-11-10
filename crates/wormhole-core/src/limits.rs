//! Resource limits on a box: what a person writes in a manifest, as the
//! properties of the systemd scope the box runs in.
//!
//! A scope, not a cgroup made by hand. The kernel lets a cgroup hand
//! limits to its children only when it holds no process itself, and the
//! cgroup wormhole runs in always holds one: wormhole. The user's systemd
//! is what owns that tree and can make a place for the box in it.

use std::fmt;

use serde::Deserialize;

/// What a manifest may limit. Absent means no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Cores, as a decimal: `1.5` is one and a half cores' worth of
    /// runtime. Not a pinning, a share of time.
    #[serde(default)]
    pub cpu: Option<String>,
    /// Memory ceiling: `512M`, `2G`, or plain bytes. The box meets the OOM
    /// killer at this, rather than the host being pushed into swap.
    #[serde(default)]
    pub memory: Option<String>,
    /// How many processes and threads the box may have at once: the cheap
    /// answer to a fork bomb, which no memory limit catches in time.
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
    /// One `systemd-run -p` property per limit. Empty when the manifest
    /// limits nothing, so such a box needs no scope and no systemd.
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

/// Cores as a person writes them, as the whole percent of one core
/// systemd reads. At least one: a limit that rounds to nothing is not one.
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

/// `512M`, `2G`, `1500`: the sizes a person writes, as bytes. Binary
/// multiples, as a memory limit means everywhere else on Linux.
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
    fn a_manifest_that_limits_nothing_asks_for_no_scope() {
        assert_eq!(Limits::default().properties(), Ok(Vec::new()));
    }

    #[test]
    fn cores_become_a_percent_of_one_core() {
        let quota = |cpu| limits(Some(cpu), None, None).properties();
        assert_eq!(quota("1.5"), Ok(vec!["CPUQuota=150%".to_owned()]));
        assert_eq!(quota("4"), Ok(vec!["CPUQuota=400%".to_owned()]));
        assert_eq!(quota("0.001"), Ok(vec!["CPUQuota=1%".to_owned()]));
    }

    #[test]
    fn sizes_are_binary_multiples() {
        let max = |memory| limits(None, Some(memory), None).properties();
        assert_eq!(max("512M"), Ok(vec!["MemoryMax=536870912".to_owned()]));
        assert_eq!(max("2g"), Ok(vec!["MemoryMax=2147483648".to_owned()]));
        assert_eq!(max("64k"), Ok(vec!["MemoryMax=65536".to_owned()]));
        assert_eq!(max(" 1500 "), Ok(vec!["MemoryMax=1500".to_owned()]));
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

    #[test]
    fn all_three_limits_are_asked_for_together() {
        assert_eq!(
            limits(Some("2"), Some("1G"), Some(256)).properties(),
            Ok(vec![
                "CPUQuota=200%".to_owned(),
                "MemoryMax=1073741824".to_owned(),
                "TasksMax=256".to_owned(),
            ])
        );
    }
}
