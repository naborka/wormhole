//! What the shipped `alphaca` hook does in a box. Kilo's rtk plugin may
//! rewrite a command only where kilo's rules give every bash command one
//! verdict; it is driven with node, a stand-in for kilo's client and a fake
//! rtk. A CLI an older image left in the home is replaced when it no longer
//! runs.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::repo_root;
use crate::common::sandbox::stderr;

/// The plugin as the hook writes it: the here-document `kilo_rtk_plugin`
/// prints. The role directory is never mounted, so the file is in the hook.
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

/// Plays kilo for each call in one node and prints the commands it would run
/// as a JSON list. A session per call: the plugin remembers agents by session.
const DRIVER: &str = r#"
const [plugin, raw] = process.argv.slice(2)
const { default: rtk } = await import(plugin)
const commands = []
for (const [index, spec] of JSON.parse(raw).entries()) {
  const sessionID = `s${index}`
  const client = {
    app: { agents: async () => ({ data: spec.agents }) },
    session: {
      get: async ({ path }) => ({
        data: path.id === sessionID ? { permission: spec.session } : undefined,
      }),
    },
  }
  const hooks = await rtk.server({ client })
  const env = Object.entries(spec.env ?? {})
  for (const [name, value] of env) process.env[name] = value
  if (spec.agent) await hooks["chat.params"]({ sessionID, agent: spec.agent })
  const output = { args: { command: spec.command } }
  await hooks["tool.execute.before"]({ tool: spec.tool, sessionID, callID: "c" }, output)
  for (const [name] of env) delete process.env[name]
  commands.push(output.args.command)
}
process.stdout.write(JSON.stringify(commands))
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

    /// The commands kilo runs once the plugin has seen each call, from one node.
    fn runs(&self, specs: &[&Value]) -> Vec<String> {
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new("node")
            .arg(self.dir.path().join("drive.mjs"))
            .arg(self.dir.path().join("rtk.mjs"))
            .arg(json!(specs).to_string())
            .env("PATH", path)
            .env_remove("RTK_DISABLED")
            .env_remove("RTK_DECLINES")
            .output()
            .expect("node runs; the role's kilo plugin is tested with it");
        assert!(output.status.success(), "{}", stderr(&output));
        serde_json::from_slice(&output.stdout).expect("a list of commands")
    }
}

/// Each case is what it checks, the call, and the command kilo should run.
fn check(cases: &[(&str, Value, &str)]) {
    let specs: Vec<&Value> = cases.iter().map(|(_, spec, _)| spec).collect();
    let ran = Kilo::new().runs(&specs);
    assert_eq!(ran.len(), cases.len(), "{ran:?}");
    for ((what, _, wanted), ran) in cases.iter().zip(&ran) {
        assert_eq!(ran, wanted, "{what}");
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
    check(&[(
        "the code agent",
        call(Some("code"), json!([])),
        "rtk git status",
    )]);
}

/// The plan agent allows `git status *` and denies the rest, so a rewrite
/// would turn an allowed command into a denied one.
#[test]
fn a_read_only_agent_runs_the_command_as_written() {
    check(&[(
        "the plan agent",
        call(Some("plan"), json!([])),
        "git status",
    )]);
}

/// Kilo appends a session's own rules to the agent's, and matches a rule's
/// permission by wildcard: `b*h` speaks for bash, `bash?` does not.
#[test]
fn a_session_rule_for_bash_by_name_or_wildcard_keeps_the_command_as_written() {
    let session = |permission| {
        call(
            Some("code"),
            json!([rule(permission, "git push *", "deny")]),
        )
    };
    check(&[
        ("a rule for bash", session("bash"), "git status"),
        ("a rule for b*h", session("b*h"), "git status"),
        ("a rule for bash?", session("bash?"), "rtk git status"),
    ]);
}

#[test]
fn an_agent_the_plugin_has_not_seen_runs_the_command_as_written() {
    let mut unlisted = call(Some("code"), json!([]));
    unlisted["agents"] = json!([plan()]);
    check(&[
        ("no agent named", call(None, json!([])), "git status"),
        ("an agent kilo does not list", unlisted, "git status"),
    ]);
}

#[test]
fn only_a_shell_command_is_rewritten() {
    let mut read = call(Some("code"), json!([]));
    read["tool"] = json!("read");
    check(&[("the read tool", read, "git status")]);
}

/// rtk answers `{}` to decline. `RTK_DISABLED=1` is the switch rtk's own
/// plugin reads.
#[test]
fn rtk_has_the_last_word_and_can_be_turned_off() {
    let with = |name: &str| {
        let mut spec = call(Some("code"), json!([]));
        spec["env"] = json!({ name: "1" });
        spec
    };
    check(&[
        ("rtk declines", with("RTK_DECLINES"), "git status"),
        ("RTK_DISABLED is set", with("RTK_DISABLED"), "git status"),
    ]);
}

/// The hook's own shell functions, cut from it: running the whole hook
/// would install real CLIs from the network.
fn hook_functions(names: &[&str]) -> String {
    let hook = fs::read_to_string(repo_root().join("roles/alphaca/hooks/preflight.sh"))
        .expect("the alphaca hook");
    names
        .iter()
        .map(|name| {
            let start = hook
                .find(&format!("\n{name}() {{\n"))
                .unwrap_or_else(|| panic!("the hook defines {name}"));
            let end = start + hook[start..].find("\n}\n").expect("the function ends") + 3;
            hook[start..end].to_owned()
        })
        .collect()
}

/// An Alpine image left a musl `claude` in the home; on Arch it cannot run,
/// and `claude update` is the one thing it cannot do.
#[test]
fn a_claude_the_image_can_no_longer_run_is_installed_again() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join(".local/bin");
    let versions = home.path().join(".local/share/claude/versions");
    let stubs = home.path().join("stubs");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&versions).expect("versions");
    fs::create_dir_all(&stubs).expect("stubs");
    // Laid out as Claude's own installer lays it out, at the version it
    // would install again: the old image's build, which cannot run here.
    fs::write(versions.join("9.9.9"), "#!/bin/sh\nexit 127\n").expect("old claude");
    make_executable(&versions.join("9.9.9"));
    std::os::unix::fs::symlink(versions.join("9.9.9"), bin.join("claude")).expect("link");
    // `curl` serves the installer. Like the real one, it keeps a version it
    // already has and only links it.
    let installer = "v=\"$HOME/.local/share/claude/versions/9.9.9\"\n\
                     if [ ! -e \"$v\" ]; then\n\
                     \x20 mkdir -p \"$(dirname \"$v\")\"\n\
                     \x20 printf '#!/bin/sh\\necho 9.9.9 \\(Claude Code\\)\\n' > \"$v\"\n\
                     \x20 chmod +x \"$v\"\n\
                     fi\n\
                     mkdir -p \"$HOME/.local/bin\"\n\
                     ln -sfn \"$v\" \"$HOME/.local/bin/claude\"\n";
    fs::write(stubs.join("installer"), installer).expect("installer");
    fs::write(
        stubs.join("curl"),
        format!("#!/bin/sh\ncat {}\n", stubs.join("installer").display()),
    )
    .expect("fake curl");
    make_executable(&stubs.join("curl"));
    let script = format!(
        "set -eu\n{}install_claude\n",
        hook_functions(&["web", "install_claude"])
    );

    let output = Command::new("sh")
        .args(["-c", &script])
        .env("HOME", home.path())
        .env(
            "PATH",
            format!("{}:{}:/usr/bin:/bin", bin.display(), stubs.display()),
        )
        .output()
        .expect("sh runs");

    assert!(output.status.success(), "{}", stderr(&output));
    let now = Command::new(bin.join("claude"))
        .arg("--version")
        .output()
        .expect("claude runs");
    assert_eq!(
        String::from_utf8_lossy(&now.stdout),
        "9.9.9 (Claude Code)\n"
    );
}
