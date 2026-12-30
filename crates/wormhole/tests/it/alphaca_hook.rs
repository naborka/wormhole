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

/// The hook's Claude subagents, written into `home`.
fn claude_agents(home: &Path) {
    let script = format!(
        "set -eu\n{}claude_agents\n",
        hook_functions(&["claude_agents", "agent", "coder_brief"])
    );
    let output = Command::new("sh")
        .args(["-c", &script])
        .env("HOME", home)
        .output()
        .expect("sh runs");
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Frontmatter keys and values, and the body after it.
fn frontmatter(text: &str) -> (Vec<(String, String)>, String) {
    let rest = text.strip_prefix("---\n").expect("starts with frontmatter");
    let (head, body) = rest.split_once("\n---\n").expect("frontmatter ends");
    let fields = head
        .lines()
        .map(|line| {
            let (key, value) = line.split_once(": ").expect("key: value");
            (key.to_owned(), value.to_owned())
        })
        .collect();
    (fields, body.to_owned())
}

/// Claude Code skips an agent file it cannot parse, without a word. A
/// plain YAML value may not hold `: ` or ` #`, so none does.
#[test]
fn every_claude_agent_parses_and_names_its_file() {
    let home = TempDir::new().expect("temp dir");

    claude_agents(home.path());

    let dir = home.path().join(".claude/agents");
    let mut seen = 0;
    for entry in fs::read_dir(&dir).expect("agents written") {
        let path = entry.expect("entry").path();
        let (fields, body) = frontmatter(&fs::read_to_string(&path).expect("agent"));
        let get = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
                .unwrap_or_else(|| panic!("{}: no {key}", path.display()))
        };
        let stem = path.file_stem().expect("stem").to_string_lossy();
        assert_eq!(get("name"), stem);
        assert!(["haiku", "sonnet"].contains(&get("model")), "{stem}");
        for (key, value) in &fields {
            assert!(
                !value.contains(": ") && !value.contains(" #"),
                "{stem}: {key} is not a plain YAML value"
            );
        }
        assert!(!body.trim().is_empty(), "{stem}: no prompt");
        seen += 1;
    }
    assert!(seen > 1, "too few agents: {seen}");
}

/// The built-in Explore runs on the main model, Opus or Fable. Ours, by
/// the same name, replaces it: Haiku, and it cannot edit.
#[test]
fn explore_runs_on_haiku_and_reads_only() {
    let home = TempDir::new().expect("temp dir");
    let explore = home.path().join(".claude/agents/Explore.md");
    fs::create_dir_all(explore.parent().expect("dir")).expect("agents dir");
    fs::write(&explore, "edited in the box\n").expect("edit");

    claude_agents(home.path());

    let (fields, _) = frontmatter(&fs::read_to_string(&explore).expect("explore"));
    assert!(fields.contains(&("model".to_owned(), "haiku".to_owned())));
    let denied = fields
        .iter()
        .find(|(k, _)| k == "disallowedTools")
        .map(|(_, v)| v.as_str())
        .expect("Explore denies tools");
    for tool in ["Edit", "Write", "NotebookEdit"] {
        assert!(denied.split(", ").any(|t| t == tool), "{tool}: {denied}");
    }
}

/// Stand-ins on `PATH` that log each call's arguments, one line per call,
/// to `calls`, and do nothing else.
fn recorders(dir: &Path, names: &[&str]) {
    for name in names {
        let path = dir.join(name);
        fs::write(
            &path,
            format!(
                "#!/bin/sh\necho \"{name} $*\" >> \"{}\"\n",
                dir.join("calls").display()
            ),
        )
        .expect("recorder");
        make_executable(&path);
    }
}

/// `body` after the hook's functions, as product `run`, with only `bin` and
/// the system on `PATH`. Returns the logged calls.
fn run_hook(home: &Path, bin: &Path, run: &str, functions: &[&str], body: &str) -> String {
    let script = format!("set -eu\nrun={run}\n{}{body}\n", hook_functions(functions));
    let output = Command::new("sh")
        .args(["-c", &script])
        .env("HOME", home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("CONTEXT7_API_KEY", "k")
        .output()
        .expect("sh runs");
    assert!(output.status.success(), "{}", stderr(&output));
    fs::read_to_string(bin.join("calls")).unwrap_or_default()
}

#[test]
fn antigravity_installs_once_and_skips_optional_setup() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(
        bin.join("curl"),
        r#"#!/bin/sh
[ "$*" = '--connect-timeout 10 --speed-limit 1024 --speed-time 30 -fsSL https://antigravity.google/cli/install.sh' ] || exit 1
echo fetched >> "$HOME/calls"
cat <<'INSTALLER'
printf '#!/bin/sh\necho agy 1.0\n' > "$HOME/.local/bin/agy"
chmod +x "$HOME/.local/bin/agy"
INSTALLER
"#,
    )
    .expect("fake curl");
    make_executable(&bin.join("curl"));

    for _ in 0..2 {
        let output = Command::new("sh")
            .arg(repo_root().join("roles/alphaca/hooks/preflight.sh"))
            .env("HOME", home.path())
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("WORMHOLE_RUN", "agy")
            .output()
            .expect("hook runs");
        assert!(output.status.success(), "{}", stderr(&output));
    }
    assert_eq!(
        fs::read_to_string(home.path().join("calls")).expect("calls"),
        "fetched\n"
    );
}

/// One box serves every folder, and claude and gemini both add a server for
/// the folder they run in unless told otherwise. Gemini takes no `--`: it
/// reads the command after it as missing.
#[test]
fn context7_is_added_for_every_folder() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join("bin");
    fs::create_dir(&bin).expect("bin");
    recorders(&bin, &["claude", "gemini"]);
    let functions = ["warn", "add_context7"];

    let claude = run_hook(home.path(), &bin, "claude", &functions, "add_context7");
    fs::remove_file(bin.join("calls")).expect("reset");
    let gemini = run_hook(home.path(), &bin, "gemini", &functions, "add_context7");

    assert!(
        claude.lines().any(|call| call
            == "claude mcp add -s user context7 --env CONTEXT7_API_KEY=k -- npx -y @upstash/context7-mcp"),
        "{claude}"
    );
    assert_eq!(
        gemini,
        "gemini mcp add -s user -e CONTEXT7_API_KEY=k context7 npx -y @upstash/context7-mcp\n"
    );
}

/// Without `--hook-only`, rtk writes its own text over `~/.gemini/GEMINI.md`,
/// which links to the box's instructions: the role's text would be gone.
#[test]
fn rtk_hooks_gemini_and_leaves_its_instructions_alone() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join("bin");
    fs::create_dir(&bin).expect("bin");
    recorders(&bin, &["rtk"]);

    let calls = run_hook(home.path(), &bin, "gemini", &["rtk_init"], "rtk_init");

    assert_eq!(calls, "rtk init -g --gemini --hook-only --auto-patch\n");
}

/// Gemini ships as an npm package. The hook takes the version GitHub calls
/// latest and installs that exact one, beside the old tree until it runs.
/// No package's install script runs: gemini needs none of them.
#[test]
fn gemini_is_the_npm_package_at_the_latest_release() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join("stubs");
    fs::create_dir(&bin).expect("stubs");
    fs::write(
        bin.join("curl"),
        "#!/bin/sh\nprintf 'location: https://github.com/google-gemini/gemini-cli/releases/tag/v9.9.9\\r\\n'\n",
    )
    .expect("fake curl");
    make_executable(&bin.join("curl"));
    // npm as `install -g --prefix DIR` lays a package out: DIR/bin/gemini.
    let npm = format!(
        "#!/bin/sh\necho \"npm $*\" >> \"{calls}\"\n\
         while [ \"$1\" != --prefix ]; do shift; done\n\
         mkdir -p \"$2/bin\"\n\
         printf '#!/bin/sh\\necho 9.9.9\\n' > \"$2/bin/gemini\"\n\
         chmod +x \"$2/bin/gemini\"\n",
        calls = bin.join("calls").display()
    );
    fs::write(bin.join("npm"), npm).expect("fake npm");
    make_executable(&bin.join("npm"));
    let local = home.path().join(".local/bin");
    let functions = [
        "web",
        "latest_tag",
        "installed_version",
        "install_tree",
        "fetch_gemini",
    ];
    let body = format!(
        "bin={}\nmkdir -p \"$bin\"\nPATH=\"$bin:$PATH\"\n\
         install_tree gemini google-gemini/gemini-cli v bin/gemini fetch_gemini\n\
         install_tree gemini google-gemini/gemini-cli v bin/gemini fetch_gemini",
        local.display()
    );

    let calls = run_hook(home.path(), &bin, "gemini", &functions, &body);

    let installs: Vec<&str> = calls.lines().collect();
    assert_eq!(installs.len(), 1, "a second start reinstalls: {calls}");
    assert!(
        installs[0].ends_with(" @google/gemini-cli@9.9.9"),
        "{calls}"
    );
    assert!(installs[0].contains(" --ignore-scripts "), "{calls}");
    let now = Command::new(local.join("gemini"))
        .arg("--version")
        .output()
        .expect("gemini runs");
    assert_eq!(String::from_utf8_lossy(&now.stdout), "9.9.9\n");
}

/// Claude's updater keeps older versions, about 400 MB each, in every box.
#[test]
fn an_update_keeps_only_the_claude_in_use() {
    let home = TempDir::new().expect("temp dir");
    let bin = home.path().join(".local/bin");
    let versions = home.path().join(".local/share/claude/versions");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&versions).expect("versions");
    for version in ["1.0.0", "1.0.1", "1.0.2"] {
        let claude = versions.join(version);
        fs::write(
            &claude,
            format!("#!/bin/sh\necho {version} \\(Claude Code\\)\n"),
        )
        .expect("a claude");
        make_executable(&claude);
    }
    std::os::unix::fs::symlink(versions.join("1.0.2"), bin.join("claude")).expect("link");
    let script = format!(
        "set -eu\nbin=\"$HOME/.local/bin\"\n{}install_claude\n",
        hook_functions(&["web", "keep_claude_in_use", "install_claude"])
    );

    let output = Command::new("sh")
        .args(["-c", &script])
        .env("HOME", home.path())
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .expect("sh runs");

    assert!(output.status.success(), "{}", stderr(&output));
    let mut kept: Vec<String> = fs::read_dir(&versions)
        .expect("versions")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    kept.sort();
    assert_eq!(kept, ["1.0.2"]);
}

fn go_hook(home: &Path, key: Option<&str>) -> std::process::Output {
    let mut command = Command::new("sh");
    command
        .arg(repo_root().join("roles/go-triad/hooks/preflight.sh"))
        .env("HOME", home)
        .env("WORMHOLE_RUN", "claude")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    if let Some(key) = key {
        command.env("ANTHROPIC_AUTH_TOKEN", key);
    }
    command.output().expect("sh runs")
}

#[test]
fn go_triad_image_installs_a_runnable_claude_binary() {
    let scratch = TempDir::new().expect("temp dir");
    let root = scratch.path();
    for dir in ["package", "stubs", "bin"] {
        fs::create_dir(root.join(dir)).expect("fixture directory");
    }
    fs::write(
        root.join("package/claude"),
        "#!/bin/sh\necho native-claude\n",
    )
    .expect("native artifact member");
    make_executable(&root.join("package/claude"));
    let archive = Command::new("tar")
        .args(["-czf", "claude-code-linux-x64.tgz", "package/claude"])
        .current_dir(root)
        .output()
        .expect("tar runs");
    assert!(archive.status.success(), "{}", stderr(&archive));
    fs::write(root.join("stubs/rustup"), "#!/bin/sh\nexit 0\n").expect("rustup fixture");
    make_executable(&root.join("stubs/rustup"));

    let manifest =
        fs::read_to_string(repo_root().join("roles/go-triad/wormhole.toml")).expect("manifest");
    let manifest = wormhole_core::manifest::parse(&manifest).expect("valid manifest");
    let recipe = manifest
        .image
        .build
        .join("\n")
        .replace("/usr/local/bin", "./bin")
        .replace("/tmp/", "./");
    let launched = Command::new("sh")
        .args(["-ec", &format!("{recipe}\n./bin/claude --version")])
        .current_dir(root)
        .env("PATH", format!("{}/stubs:/usr/bin:/bin", root.display()))
        .output()
        .expect("build commands run");
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(
        String::from_utf8_lossy(&launched.stdout).lines().last(),
        Some("native-claude")
    );
}

#[test]
fn go_triad_requires_a_key_before_writing_settings() {
    let home = TempDir::new().expect("temp dir");

    let output = go_hook(home.path(), None);

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("ANTHROPIC_AUTH_TOKEN"),
        "{}",
        stderr(&output)
    );
    assert!(!home.path().join(".claude/settings.json").exists());
}

#[test]
fn go_triad_uses_one_model_for_everything() {
    let home = TempDir::new().expect("temp dir");
    let claude = home.path().join(".claude");
    fs::create_dir_all(claude.join("agents")).expect("Claude home");
    let settings_file = claude.join("settings.json");
    fs::write(
        &settings_file,
        r#"{"preferredNotifChannel":"terminal_bell","fallbackModel":["hy4"],"modelPicker":{"replaceBuiltInOptions":true,"options":[]}}"#,
    )
    .expect("existing settings");
    fs::write(claude.join("agents/implement.md"), "old worker").expect("stale worker");
    fs::write(claude.join("agents/scout.md"), "old scout").expect("stale scout");

    let key = "oc_sk_test_only";
    let output = go_hook(home.path(), Some(key));

    assert!(output.status.success(), "{}", stderr(&output));
    let settings = fs::read_to_string(settings_file).expect("Claude settings");
    assert!(!settings.contains(key));
    assert!(!stderr(&output).contains(key));
    assert!(!String::from_utf8_lossy(&output.stdout).contains(key));
    let settings: Value = serde_json::from_str(&settings).expect("settings JSON");
    let model = "deepseek-v4.1-flash";
    assert_eq!(settings["model"], model);
    assert_eq!(settings["availableModels"], json!([model]));
    assert_eq!(settings["enforceAvailableModels"], true);
    assert!(settings.get("modelPicker").is_none());
    assert!(settings.get("fallbackModel").is_none());
    assert_eq!(settings["preferredNotifChannel"], "terminal_bell");
    for alias in [
        "ANTHROPIC_DEFAULT_OPUS_MODEL",
        "ANTHROPIC_DEFAULT_FABLE_MODEL",
        "ANTHROPIC_DEFAULT_SONNET_MODEL",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        "CLAUDE_CODE_SUBAGENT_MODEL",
    ] {
        assert_eq!(settings["env"][alias], model, "{alias}");
    }
    assert!(!claude.join("agents/implement.md").exists());
    assert!(!claude.join("agents/scout.md").exists());
}

#[test]
fn go_triad_reminds_of_the_brief_once_and_keeps_other_hooks() {
    let home = TempDir::new().expect("temp dir");
    let claude = home.path().join(".claude");
    fs::create_dir_all(&claude).expect("Claude home");
    let settings_file = claude.join("settings.json");
    let own = json!({"hooks": [{"type": "command", "command": "echo own"}]});
    fs::write(
        &settings_file,
        json!({"hooks": {"UserPromptSubmit": [own]}}).to_string(),
    )
    .expect("existing settings");
    let role = repo_root().join("roles/go-triad");
    let manifest = fs::read_to_string(role.join("wormhole.toml")).expect("manifest");
    let manifest = wormhole_core::manifest::parse(&manifest).expect("valid manifest");
    let rules = role.join(manifest.agent.rules.expect("role names its rules"));
    let seeded = home.path().join("rules");
    fs::create_dir(&seeded).expect("rules in the home");
    for rule in fs::read_dir(rules).expect("rules folder").flatten() {
        fs::copy(rule.path(), seeded.join(rule.file_name())).expect("seeded rule");
    }

    for _ in 0..2 {
        let output = go_hook(home.path(), Some("oc_sk_test_only"));
        assert!(output.status.success(), "{}", stderr(&output));
    }

    let settings = fs::read_to_string(settings_file).expect("Claude settings");
    let settings: Value = serde_json::from_str(&settings).expect("settings JSON");
    let hooks = settings["hooks"]["UserPromptSubmit"]
        .as_array()
        .expect("hook list");
    assert_eq!(hooks.len(), 2, "{hooks:?}");
    assert_eq!(hooks[0], own);
    let command = hooks[1]["hooks"][0]["command"].as_str().expect("command");
    let reminder = Command::new("sh")
        .args(["-c", command])
        .env("HOME", home.path())
        .output()
        .expect("sh runs");
    assert!(reminder.status.success(), "{}", stderr(&reminder));
    assert!(String::from_utf8_lossy(&reminder.stdout).contains("brief"));
}
