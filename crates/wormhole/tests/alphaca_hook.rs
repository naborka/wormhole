//! What the shipped `alphaca` hook writes into a box. The role directory is
//! never mounted, so a file the hook needs travels inside the hook, and
//! nothing runs it until a box starts.
//!
//! Kilo's rtk plugin is one: it rewrites a command before kilo judges it, so
//! it may rewrite only where kilo's rules give every bash command one
//! verdict. Driven here with node, a stand-in for kilo's client and an rtk
//! that rewrites everything it is shown.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

mod common;
use common::repo_root;

/// The plugin, as the hook writes it: the here-document `kilo_rtk_plugin`
/// prints.
fn plugin() -> String {
    let hook = fs::read_to_string(repo_root().join("roles/alphaca/hooks/preflight.sh"))
        .expect("the alphaca hook");
    let body = hook
        .split_once("<<'PLUGIN'\n")
        .and_then(|(_, rest)| rest.split_once("\nPLUGIN\n"))
        .map(|(body, _)| body)
        .expect("the hook carries the plugin as a <<'PLUGIN' here-document");
    format!("{body}\n")
}

/// Loads the plugin, announces the session's agent the way kilo does before
/// each model call, then hands it one tool call. Prints the command kilo
/// would run.
const DRIVER: &str = r#"
const [plugin, raw] = process.argv.slice(2)
const spec = JSON.parse(raw)
const { default: rtk } = await import(plugin)
const client = {
  app: { agents: async () => ({ data: spec.agents }) },
  session: {
    get: async ({ path }) => ({ data: path.id === "s" ? { permission: spec.session } : undefined }),
  },
}
const hooks = await rtk.server({ client })
if (spec.agent) await hooks["chat.params"]({ sessionID: "s", agent: spec.agent })
const output = { args: { command: spec.command } }
await hooks["tool.execute.before"]({ tool: spec.tool, sessionID: "s", callID: "c" }, output)
process.stdout.write(output.args.command)
"#;

/// rtk's OpenCode hook answers `{"command": ...}` with the rewrite, or `{}`.
const FAKE_RTK: &str = r#"#!/bin/sh
[ "$1 $2" = "hook opencode" ] || exit 2
shift 2
if [ -n "${RTK_DECLINES:-}" ]; then echo '{}'; else printf '{"command":"rtk %s"}\n' "$*"; fi
"#;

struct Kilo {
    dir: TempDir,
}

impl Kilo {
    fn new() -> Self {
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("rtk.mjs"), plugin()).expect("plugin");
        fs::write(dir.path().join("drive.mjs"), DRIVER).expect("driver");
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).expect("bin");
        fs::write(bin.join("rtk"), FAKE_RTK).expect("fake rtk");
        make_executable(&bin.join("rtk"));
        Self { dir }
    }

    /// The command kilo runs once the plugin has seen this call.
    fn runs(&self, spec: &Value, env: &[(&str, &str)]) -> String {
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new("node")
            .arg(self.dir.path().join("drive.mjs"))
            .arg(self.dir.path().join("rtk.mjs"))
            .arg(spec.to_string())
            .env("PATH", path)
            .env_remove("RTK_DISABLED")
            .envs(env.iter().copied())
            .output()
            .expect("node runs; the role's kilo plugin is tested with it");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8")
    }
}

fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn rule(permission: &str, pattern: &str, action: &str) -> Value {
    json!({ "permission": permission, "pattern": pattern, "action": action })
}

/// The rules kilo gives its `code` agent in a box: everything allowed, the
/// overlay's `*` last, and rules for other tools after it.
fn code() -> Value {
    json!({
        "name": "code",
        "permission": [
            rule("*", "*", "allow"),
            rule("bash", "*", "ask"),
            rule("*", "*", "allow"),
            rule("read", "*.env", "ask"),
        ],
    })
}

/// Kilo's read-only agents: nothing, then a list of what may run.
fn plan() -> Value {
    json!({
        "name": "plan",
        "permission": [
            rule("*", "*", "allow"),
            rule("bash", "*", "deny"),
            rule("bash", "git status *", "allow"),
        ],
    })
}

fn call(agent: Option<&str>, session: Value) -> Value {
    json!({
        "agents": [code(), plan()],
        "agent": agent,
        "session": session,
        "tool": "bash",
        "command": "git status",
    })
}

#[test]
fn a_command_is_rewritten_where_every_command_gets_one_verdict() {
    let kilo = Kilo::new();
    assert_eq!(
        kilo.runs(&call(Some("code"), json!([])), &[]),
        "rtk git status"
    );
}

/// A plan box allows `git status *` and denies the rest, so the rewrite
/// would turn an allowed command into a denied one.
#[test]
fn a_read_only_agent_runs_the_command_as_written() {
    let kilo = Kilo::new();
    assert_eq!(kilo.runs(&call(Some("plan"), json!([])), &[]), "git status");
}

/// Kilo appends a session's own rules to the agent's; one naming a command
/// judges its spelling as surely as an agent's would.
#[test]
fn a_session_rule_for_one_command_keeps_every_command_as_written() {
    let kilo = Kilo::new();
    let session = json!([rule("bash", "git push *", "deny")]);
    assert_eq!(kilo.runs(&call(Some("code"), session), &[]), "git status");
}

/// Kilo matches a rule's permission by wildcard: `b*h` speaks for bash,
/// `bash?` does not.
#[test]
fn a_wildcard_permission_counts_as_a_rule_for_bash() {
    let kilo = Kilo::new();
    let session = json!([rule("b*h", "git push *", "deny")]);
    assert_eq!(kilo.runs(&call(Some("code"), session), &[]), "git status");
    let session = json!([rule("bash?", "git push *", "deny")]);
    assert_eq!(
        kilo.runs(&call(Some("code"), session), &[]),
        "rtk git status"
    );
}

/// A call from a session whose agent was never announced, or whose rules
/// cannot be read, is not guessed at.
#[test]
fn an_agent_the_plugin_has_not_seen_runs_the_command_as_written() {
    let kilo = Kilo::new();
    assert_eq!(kilo.runs(&call(None, json!([])), &[]), "git status");
    let mut unknown = call(Some("code"), json!([]));
    unknown["agents"] = json!([plan()]);
    assert_eq!(kilo.runs(&unknown, &[]), "git status");
}

#[test]
fn only_a_shell_command_is_rewritten() {
    let kilo = Kilo::new();
    let mut read = call(Some("code"), json!([]));
    read["tool"] = json!("read");
    assert_eq!(kilo.runs(&read, &[]), "git status");
}

/// rtk answers `{}` when its own reading of the rules says no, and
/// `RTK_DISABLED=1` turns rewriting off for the session, as in rtk's own
/// plugin.
#[test]
fn rtk_has_the_last_word_and_can_be_turned_off() {
    let kilo = Kilo::new();
    let spec = call(Some("code"), json!([]));
    assert_eq!(kilo.runs(&spec, &[("RTK_DECLINES", "1")]), "git status");
    assert_eq!(kilo.runs(&spec, &[("RTK_DISABLED", "1")]), "git status");
}
