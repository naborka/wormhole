//! Doctor verdict: probe facts in, verdict out. The `wormhole` crate
//! gathers the facts; every judgement, failure message included, is made here.

pub mod outcome;
pub mod parse;

use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    UserNamespaces,
    MaxUserNamespaces,
    ConfinedPaths,
    Limits,
    Reflink,
    Landlock,
    Pasta,
}

impl Probe {
    pub const ALL: [Probe; 7] = [
        Probe::UserNamespaces,
        Probe::MaxUserNamespaces,
        Probe::ConfinedPaths,
        Probe::Limits,
        Probe::Reflink,
        Probe::Landlock,
        Probe::Pasta,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Probe::UserNamespaces => "unprivileged user namespaces",
            Probe::MaxUserNamespaces => "user.max_user_namespaces",
            Probe::ConfinedPaths => "confined paths (openat2)",
            Probe::Limits => "limits (a systemd scope)",
            Probe::Reflink => "reflink in the data home",
            Probe::Landlock => "landlock scopes",
            Probe::Pasta => "pasta (a box's own network)",
        }
    }
}

/// `Fail` blocks wormhole on this host; `Info` does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail(String),
    Info(String),
}

impl Outcome {
    /// The one word `wormhole doctor` and the host tab both say for this.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Outcome::Pass => "ok",
            Outcome::Fail(_) => "FAIL",
            Outcome::Info(_) => "info",
        }
    }

    /// What was found, when there is more to say than the word.
    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            Outcome::Pass => None,
            Outcome::Fail(detail) | Outcome::Info(detail) => Some(detail),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub probe: Probe,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Unusable,
}

impl Status {
    pub fn exit_code(self) -> i32 {
        match self {
            Status::Ok => 0,
            Status::Unusable => 1,
        }
    }

    /// The last line of every report of the probes.
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Status::Ok => "verdict: ok",
            Status::Unusable => "verdict: this host cannot run wormhole",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub status: Status,
    pub results: Vec<ProbeResult>,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for r in &self.results {
            let (word, name) = (r.outcome.word(), r.probe.name());
            match r.outcome.detail() {
                None => writeln!(f, "{word:<4} {name}")?,
                Some(detail) => writeln!(f, "{word:<4} {name}: {detail}")?,
            }
        }
        writeln!(f, "{}", self.status.sentence())
    }
}

pub fn evaluate(results: Vec<ProbeResult>) -> Verdict {
    let failed = results
        .iter()
        .any(|r| matches!(r.outcome, Outcome::Fail(_)));
    Verdict {
        status: if failed { Status::Unusable } else { Status::Ok },
        results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_pass() -> Vec<ProbeResult> {
        Probe::ALL
            .iter()
            .map(|&probe| ProbeResult {
                probe,
                outcome: Outcome::Pass,
            })
            .collect()
    }

    fn with_outcome(probe: Probe, outcome: Outcome) -> Vec<ProbeResult> {
        all_pass()
            .into_iter()
            .map(|r| {
                if r.probe == probe {
                    ProbeResult {
                        probe,
                        outcome: outcome.clone(),
                    }
                } else {
                    r
                }
            })
            .collect()
    }

    #[test]
    fn all_probes_passing_is_ok_with_exit_zero() {
        let verdict = evaluate(all_pass());
        assert_eq!(verdict.status, Status::Ok);
        assert_eq!(verdict.status.exit_code(), 0);
        assert!(verdict.to_string().contains("verdict: ok\n"));
    }

    #[test]
    fn any_failed_probe_is_unusable_with_its_own_message() {
        for probe in Probe::ALL {
            let verdict = evaluate(with_outcome(probe, Outcome::Fail("boom".to_owned())));
            assert_eq!(verdict.status, Status::Unusable, "{}", probe.name());
            assert_eq!(verdict.status.exit_code(), 1);
            let fail_line = format!("FAIL {}: boom\n", probe.name());
            let rendered = verdict.to_string();
            assert!(
                rendered.contains(&fail_line),
                "missing {fail_line:?} in {rendered:?}"
            );
        }
    }

    #[test]
    fn informational_outcome_stays_ok_but_is_recorded() {
        let verdict = evaluate(with_outcome(
            Probe::Reflink,
            Outcome::Info("absent".to_owned()),
        ));
        assert_eq!(verdict.status, Status::Ok);
        assert!(
            verdict
                .to_string()
                .contains("info reflink in the data home: absent\n")
        );
    }

    #[test]
    fn two_failures_report_both_lines() {
        let mut results = with_outcome(Probe::UserNamespaces, Outcome::Fail("EPERM".to_owned()));
        for r in &mut results {
            if r.probe == Probe::ConfinedPaths {
                r.outcome = Outcome::Fail("ENOSYS".to_owned());
            }
        }
        let verdict = evaluate(results);
        assert_eq!(verdict.status, Status::Unusable);
        let rendered = verdict.to_string();
        assert!(rendered.contains("FAIL unprivileged user namespaces: EPERM\n"));
        assert!(rendered.contains("FAIL confined paths (openat2): ENOSYS\n"));
    }
}
