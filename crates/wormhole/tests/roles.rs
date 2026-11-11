//! Roles: reaching one by directory, installed name or pinned commit, the
//! `wormhole role` verbs, and what a box made from a role keeps. A fetched
//! role comes from a git repository built on this disk: `git` and no network.

use std::path::PathBuf;
use std::process::Command;

use wormhole_core::{paths, source};

mod common;
use common::on_a_terminal;
use common::sandbox::{Base, RUNS_CLAUDE, Sandbox, a_manifest, stderr, stdout, write_manifest};

/// A git repository holding `files`: its path, and the commit to pin.
fn repo(sandbox: &Sandbox, files: &[(&str, &str)]) -> (String, String) {
    let repo = sandbox.path().join("remote");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for (name, content) in files {
        std::fs::write(repo.join(name), content).expect("repo file");
    }
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git should run");
        assert!(output.status.success(), "git {args:?}: {}", stderr(&output));
        stdout(&output).trim().to_owned()
    };
    git(&["init", "--quiet"]);
    // Lets a fetch ask for any commit by hash, as wormhole does and GitHub
    // allows.
    git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
    git(&["add", "-A"]);
    git(&["commit", "--quiet", "-m", "the role"]);
    (repo.display().to_string(), git(&["rev-parse", "HEAD"]))
}

fn role_repo(sandbox: &Sandbox, extra: &str) -> (String, String) {
    repo(
        sandbox,
        &[
            ("wormhole.toml", &role_manifest(extra)),
            ("ROLE.md", "You are the fetched role.\n"),
        ],
    )
}

/// A pin fetched and installed under `name`, but not approved. Arranged by
/// hand because `role add` needs a terminal to ask on.
fn fetch(sandbox: &Sandbox, url: &str, sha: &str, name: &str) {
    let checkout = checkout(sandbox, sha);
    // One checkout per commit: a second name for it fetches nothing.
    if !checkout.is_dir() {
        std::fs::create_dir_all(&checkout).expect("checkout dir");
        let out = Command::new("git")
            .args(["clone", "--quiet", url, "."])
            .current_dir(&checkout)
            .output()
            .expect("git clone");
        assert!(out.status.success(), "{}", stderr(&out));
        std::fs::remove_dir_all(checkout.join(".git")).expect("bookkeeping removed");
    }
    sandbox.pointer(name, url, sha);
}

fn approve(sandbox: &Sandbox, sha: &str) {
    std::fs::write(
        paths::approval_file(sandbox.data(), sha),
        "approved by the test",
    )
    .expect("approval written");
}

fn checkout(sandbox: &Sandbox, sha: &str) -> PathBuf {
    paths::checkout_dir(sandbox.data(), sha)
}

/// A role directory beside the workspace, with a manifest in it.
fn role_dir(sandbox: &Sandbox, name: &str, extra: &str) -> PathBuf {
    let dir = sandbox.path().join(name);
    std::fs::create_dir_all(&dir).expect("role dir");
    std::fs::write(dir.join("wormhole.toml"), role_manifest(extra)).expect("role manifest");
    dir
}

fn installed(sandbox: &Sandbox, name: &str) -> PathBuf {
    paths::role_dir(sandbox.config(), name)
}

/// A manifest whose base no fetch can reach, so no test here touches the
/// network. `extra` follows the `[image]` keys.
fn role_manifest(extra: &str) -> String {
    a_manifest(&Base::nowhere("here"), extra)
}

#[test]
fn a_role_fetched_from_a_repository_builds_like_any_other() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");
    fetch(&sandbox, &url, &sha, "fetched");
    approve(&sandbox, &sha);

    let output = sandbox.wormhole(&["build", "--role", "fetched"]);
    // Failing at the fetch of the base proves the role resolved.
    let stdout = stdout(&output);
    assert!(stdout.contains(&sha[..12]), "{stdout}");
    assert!(
        stderr(&output).contains("cannot fetch"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_pin_with_no_checkout_refuses_and_names_the_command() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");
    sandbox.pointer("fetched", &url, &sha);

    let output = sandbox.wormhole(&["build", "--role", "fetched"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("has not fetched"), "{refusal}");
    assert!(refusal.contains("wormhole role add"), "{refusal}");
}

#[test]
fn a_fetched_but_unapproved_pin_refuses_before_anything_is_built() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");
    fetch(&sandbox, &url, &sha, "fetched");

    let output = sandbox.wormhole(&["build", "--role", "fetched"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("not approved"), "{refusal}");
    assert!(
        !sandbox.data().join("wormhole/images").exists(),
        "{refusal}"
    );
}

#[test]
fn a_bare_remote_ref_without_a_terminal_is_refused() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");

    let output = sandbox.wormhole(&["build", "--role", &format!("file://{url}@{sha}")]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("wormhole role add"), "{refusal}");
    assert!(
        !sandbox.data().join("wormhole/checkouts").exists(),
        "{refusal}"
    );
}

#[test]
fn an_unpinned_ref_is_refused_before_anything_is_fetched() {
    let sandbox = Sandbox::new();
    for reference in ["github:you/role", "github:you/role@main"] {
        let output = sandbox.wormhole(&["role", "add", reference]);
        assert!(!output.status.success(), "{reference}: {output:?}");
        let refusal = stderr(&output);
        assert!(
            refusal.contains("names no commit"),
            "{reference}: {refusal}"
        );
    }
    assert!(!sandbox.data().join("wormhole/checkouts").exists());
}

#[test]
fn a_repository_without_a_manifest_is_refused_and_leaves_no_checkout() {
    let sandbox = Sandbox::new();
    let (url, sha) = repo(&sandbox, &[("README.md", "not a role\n")]);

    let output = sandbox.wormhole(&["role", "add", &format!("{url}@{sha}")]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr(&output).contains("is not a role"),
        "{}",
        stderr(&output)
    );
    assert!(
        !checkout(&sandbox, &sha).exists(),
        "a checkout survived a refusal"
    );
}

#[test]
fn adding_over_a_hand_written_role_is_refused() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");
    let mine = paths::role_dir(sandbox.config(), "mine");
    std::fs::create_dir_all(&mine).expect("role dir");
    std::fs::write(mine.join("wormhole.toml"), role_manifest("")).expect("my manifest");

    let output = sandbox.wormhole(&["role", "add", &format!("{url}@{sha}"), "--as", "mine"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr(&output).contains("a directory you wrote"),
        "{}",
        stderr(&output)
    );
    assert!(std::fs::read_to_string(mine.join("wormhole.toml")).is_ok());
}

#[test]
fn a_role_name_that_is_not_a_role_is_refused_by_name() {
    let sandbox = Sandbox::new();
    std::fs::create_dir_all(paths::role_dir(sandbox.config(), "hollow")).expect("role dir");

    let output = sandbox.wormhole(&["build", "--role", "hollow"]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(refusal.contains("no role hollow"), "{refusal}");
    assert!(refusal.contains("wormhole role add"), "{refusal}");
}

#[test]
fn two_names_for_one_commit_share_its_checkout_and_its_approval() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "[agent]\nrun = \"claude\"\n");
    fetch(&sandbox, &url, &sha, "first");
    fetch(&sandbox, &url, &sha, "second");
    approve(&sandbox, &sha);

    for name in ["first", "second"] {
        let output = sandbox.wormhole(&["build", "--role", name]);
        assert!(
            stderr(&output).contains("cannot fetch"),
            "{name}: {}",
            stderr(&output)
        );
    }
    let fetched: Vec<_> = std::fs::read_dir(sandbox.data().join("wormhole/checkouts"))
        .expect("checkouts")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(fetched.len(), 1, "{fetched:?}");
}

#[test]
fn a_pointer_edited_to_float_is_refused() {
    let sandbox = Sandbox::new();
    let role = paths::role_dir(sandbox.config(), "floating");
    std::fs::create_dir_all(&role).expect("role dir");
    std::fs::write(
        role.join(source::POINTER),
        "version = 1\nurl = \"https://x.test/r\"\nsha = \"main\"\n",
    )
    .expect("pointer written");

    let output = sandbox.wormhole(&["build", "--role", "floating"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr(&output).contains("names no commit"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn approving_on_a_terminal_installs_the_role_and_never_asks_twice() {
    let sandbox = Sandbox::new();
    // A recipe with a build line: the part that executes must be on the screen.
    let (url, sha) = role_repo(
        &sandbox,
        "packages = [\"ripgrep\"]\nbuild = [\"echo built-by-a-stranger\"]\n\
         [agent]\nrun = \"claude\"\n",
    );

    // `j` scrolls to the build lines at the end of the recipe; enter approves.
    let seen = common::shown(&on_a_terminal(
        sandbox.command(&[
            "role",
            "add",
            &format!("file://{url}@{sha}"),
            "--as",
            "smoke",
        ]),
        "enter start",
        b"jjjjjjjjjj\r",
    ));

    assert!(seen.contains("echo built-by-a-stranger"), "{seen}");
    assert!(seen.contains("ripgrep"), "{seen}");

    let pointer =
        std::fs::read_to_string(paths::role_dir(sandbox.config(), "smoke").join(source::POINTER))
            .expect("pointer written");
    assert!(pointer.contains(&sha), "{pointer}");
    assert!(pointer.contains("version = 1"), "{pointer}");
    assert!(
        checkout(&sandbox, &sha).join("wormhole.toml").is_file(),
        "the commit was not kept"
    );
    // `.git` is the fetch's bookkeeping, not the role.
    assert!(!checkout(&sandbox, &sha).join(".git").exists());

    // Reaching the fetch of the base means nothing asked again.
    let output = sandbox.wormhole(&["build", "--role", "smoke"]);
    let refusal = stderr(&output);
    assert!(refusal.contains("cannot fetch"), "{refusal}");
    assert!(!refusal.contains("not approved"), "{refusal}");
}

#[test]
fn a_local_role_is_installed_by_its_directory() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "[agent]\nrun = \"claude\"\n");

    let added = sandbox.wormhole(&["role", "add", dir.to_str().expect("utf-8")]);
    assert!(added.status.success(), "{}", stderr(&added));

    let listed = sandbox.wormhole(&["role", "list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert!(stdout(&listed).contains("alphaca"), "{}", stdout(&listed));
}

#[test]
fn an_installed_local_role_still_follows_its_directory() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "[agent]\nrun = \"claude\"\n");
    assert!(
        sandbox
            .wormhole(&["role", "add", dir.to_str().expect("utf-8")])
            .status
            .success()
    );

    std::fs::write(
        dir.join("wormhole.toml"),
        role_manifest("[access]\ngrants = [\"~/.ssh\"]\n"),
    )
    .expect("edit the role");

    let shown = sandbox.wormhole(&["role", "show", "alphaca"]);
    assert!(shown.status.success(), "{}", stderr(&shown));
    assert!(stdout(&shown).contains(".ssh"), "{}", stdout(&shown));
}

#[test]
fn a_local_role_can_be_named_and_a_name_that_cannot_be_typed_is_refused() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "");
    let path = dir.to_str().expect("utf-8");

    assert!(
        sandbox
            .wormhole(&["role", "add", path, "--as", "java"])
            .status
            .success()
    );
    assert!(installed(&sandbox, "java").exists());

    let refused = sandbox.wormhole(&["role", "add", path, "--as", "bad.name"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("cannot name a role"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_directory_without_a_manifest_is_not_installable() {
    let sandbox = Sandbox::new();
    let empty = sandbox.path().join("empty");
    std::fs::create_dir_all(&empty).expect("dir");

    let refused = sandbox.wormhole(&["role", "add", empty.to_str().expect("utf-8")]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("wormhole.toml"),
        "{}",
        stderr(&refused)
    );
}

/// A bare word is never read as a path, even when a directory has that name.
#[test]
fn a_bare_name_that_is_a_directory_here_says_so() {
    let sandbox = Sandbox::new();
    let here = sandbox.workspace().join("alphaca");
    std::fs::create_dir_all(&here).expect("dir");
    std::fs::write(here.join("wormhole.toml"), role_manifest("")).expect("manifest");

    let refused = sandbox.wormhole(&["build", "--role", "alphaca"]);
    assert!(!refused.status.success());
    let said = stderr(&refused);
    assert!(said.contains("./alphaca"), "{said}");
    assert!(said.contains("role add"), "{said}");
}

#[test]
fn a_role_named_something_unusable_is_not_listed() {
    let sandbox = Sandbox::new();
    let roles = paths::roles_dir(sandbox.config());
    std::fs::create_dir_all(roles.join("bad.name")).expect("roles dir");
    std::fs::write(roles.join("bad.name/wormhole.toml"), role_manifest("")).expect("manifest");

    let listed = sandbox.wormhole(&["role", "list"]);
    assert!(!stdout(&listed).contains("bad.name"), "{}", stdout(&listed));
}

#[test]
fn role_list_says_where_each_role_points_and_whether_it_can_start() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "");
    sandbox.wormhole(&["role", "add", dir.to_str().expect("utf-8")]);
    let (url, sha) = role_repo(&sandbox, "");
    sandbox.pointer("java", &url, &sha);

    let listed = sandbox.wormhole(&["role", "list"]);
    let said = stdout(&listed);
    assert!(said.contains("alphaca"), "{said}");
    assert!(said.contains(dir.to_str().expect("utf-8")), "{said}");
    assert!(said.contains("java"), "{said}");
    assert!(said.contains(&url), "{said}");
    // A pin never fetched here is listed with the `role add` that fetches it.
    assert!(said.contains("role add"), "{said}");
}

#[test]
fn role_list_with_nothing_installed_says_so() {
    let sandbox = Sandbox::new();
    let listed = sandbox.wormhole(&["role", "list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert!(stdout(&listed).contains("no roles"), "{}", stdout(&listed));
}

#[test]
fn role_remove_takes_the_name_back_and_leaves_the_directory_alone() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "");
    sandbox.wormhole(&["role", "add", dir.to_str().expect("utf-8")]);

    let removed = sandbox.wormhole(&["role", "remove", "alphaca"]);
    assert!(removed.status.success(), "{}", stderr(&removed));
    assert!(!installed(&sandbox, "alphaca").exists());
    assert!(
        dir.join("wormhole.toml").is_file(),
        "removing the name deleted the role"
    );
}

#[test]
fn role_remove_refuses_a_path_and_deletes_nothing() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "");
    sandbox.wormhole(&["role", "add", dir.to_str().expect("utf-8")]);

    for name in [dir.to_str().expect("utf-8"), "..", "../..", "."] {
        let refused = sandbox.wormhole(&["role", "remove", name]);
        assert!(!refused.status.success(), "{name} was removed");
        assert!(
            stderr(&refused).contains("cannot name a role"),
            "{}",
            stderr(&refused)
        );
    }
    assert!(dir.join("wormhole.toml").is_file());
    assert!(installed(&sandbox, "alphaca").exists());
}

#[test]
fn role_remove_leaves_a_hand_written_role_alone() {
    let sandbox = Sandbox::new();
    let mine = installed(&sandbox, "mine");
    std::fs::create_dir_all(&mine).expect("role dir");
    std::fs::write(mine.join("wormhole.toml"), role_manifest("")).expect("my manifest");

    let refused = sandbox.wormhole(&["role", "remove", "mine"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("a directory you wrote"),
        "{}",
        stderr(&refused)
    );
    assert!(mine.join("wormhole.toml").is_file());
}

#[test]
fn role_remove_takes_a_pin_back_and_keeps_its_checkout() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "");
    fetch(&sandbox, &url, &sha, "smoke");

    let removed = sandbox.wormhole(&["role", "remove", "smoke"]);
    assert!(removed.status.success(), "{}", stderr(&removed));
    assert!(!installed(&sandbox, "smoke").exists());
    assert!(checkout(&sandbox, &sha).is_dir());
}

#[test]
fn removing_a_role_that_is_not_installed_says_so() {
    let sandbox = Sandbox::new();
    let refused = sandbox.wormhole(&["role", "remove", "nothing"]);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("nothing"), "{}", stderr(&refused));
}

#[test]
fn role_show_previews_a_directory_without_installing_it() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "[access]\ngrants = [\"~/.ssh\"]\n");

    let shown = sandbox.wormhole(&["role", "show", dir.to_str().expect("utf-8")]);
    assert!(shown.status.success(), "{}", stderr(&shown));
    assert!(stdout(&shown).contains(".ssh"), "{}", stdout(&shown));
    assert!(
        !installed(&sandbox, "alphaca").exists(),
        "show installed it"
    );
}

#[test]
fn a_workspace_manifest_can_hand_its_box_to_a_role() {
    let sandbox = Sandbox::new();
    let dir = role_dir(&sandbox, "alphaca", "[agent]\nrun = \"claude\"\n");
    std::fs::write(
        sandbox.workspace().join("wormhole.toml"),
        format!("version = 1\nrole = \"{}\"\n", dir.display()),
    )
    .expect("a workspace manifest naming a role");

    let output = sandbox.wormhole(&["build"]);
    let said = stdout(&output);
    assert!(said.contains("alphaca"), "{said}");
    // Failing at the fetch of the base means the role's recipe was read.
    assert!(
        stderr(&output).contains("cannot fetch"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn an_explicit_role_beats_the_one_the_workspace_names() {
    let sandbox = Sandbox::new();
    let named = role_dir(&sandbox, "named", "");
    let typed = role_dir(&sandbox, "typed", "");
    std::fs::write(
        sandbox.workspace().join("wormhole.toml"),
        format!("version = 1\nrole = \"{}\"\n", named.display()),
    )
    .expect("a workspace manifest naming a role");

    let said = stdout(&sandbox.wormhole(&["build", "--role", typed.to_str().expect("utf-8")]));
    assert!(said.contains("typed"), "{said}");
    assert!(!said.contains("named"), "{said}");
}

#[test]
fn a_workspace_that_names_a_role_and_carries_a_recipe_is_refused() {
    let sandbox = Sandbox::new();
    std::fs::write(
        sandbox.workspace().join("wormhole.toml"),
        format!(
            "version = {}\nrole = \"alphaca\"\n[image]\n\
             base = \"file:///nothing/here.tar.gz\"\nbase_sha256 = \"{}\"\n",
            wormhole_core::manifest::VERSION,
            "0".repeat(64)
        ),
    )
    .expect("a manifest that does both");

    let refused = sandbox.wormhole(&["build"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("carries no recipe of its own"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_workspace_naming_an_unfetched_pin_refuses_and_names_the_command() {
    let sandbox = Sandbox::new();
    let (url, sha) = role_repo(&sandbox, "");
    std::fs::write(
        sandbox.workspace().join("wormhole.toml"),
        format!("version = 1\nrole = \"{url}@{sha}\"\n"),
    )
    .expect("a workspace manifest naming a pin");

    let refused = sandbox.wormhole(&["build"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("wormhole role add"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_role_serves_a_workspace_without_a_manifest() {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\ninstructions = \"ROLE.md\"\n",
    );
    std::fs::write(role.join("ROLE.md"), "You test things.\n").expect("role instructions");

    let build = sandbox.wormhole(&["build", "--role", "tester"]);
    assert!(build.status.success(), "{}", stderr(&build));

    sandbox.start(&["--role", "tester"]);
    let text = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md"))
        .expect("instructions seeded");
    assert!(text.contains("You test things."), "{text}");
}

#[test]
fn an_explicit_role_beats_the_workspace_manifest() {
    let sandbox = Sandbox::new();
    let base = sandbox.rootfs();
    write_manifest(
        sandbox.workspace(),
        &base,
        "[agent]\nrun = \"claude\"\ninstructions = \"WS.md\"\n",
    );
    std::fs::write(sandbox.workspace().join("WS.md"), "From the workspace.\n")
        .expect("ws instructions");
    let role = write_manifest(
        &sandbox.config().join("wormhole/roles/tester"),
        &base,
        "[agent]\nrun = \"claude\"\ninstructions = \"ROLE.md\"\n",
    );
    std::fs::write(role.join("ROLE.md"), "From the role.\n").expect("role instructions");
    assert!(sandbox.build().status.success());

    let output = sandbox.start(&["--role", "tester"]);
    assert!(
        stdout(&output).contains("manifest: role tester"),
        "the box must say which manifest it uses:\n{}",
        stdout(&output)
    );
    let text = std::fs::read_to_string(sandbox.kept_home().join("AGENTS.md"))
        .expect("instructions seeded");
    assert!(text.contains("From the role."), "{text}");
    assert!(!text.contains("From the workspace."), "{text}");
}

#[test]
fn a_role_can_be_named_by_its_path() {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.path().join("elsewhere/tester"),
        &sandbox.rootfs(),
        "",
    );

    for named_as in [role.display().to_string(), "../elsewhere/tester".to_owned()] {
        let output = sandbox.wormhole(&["build", "--role", &named_as]);
        assert!(
            output.status.success(),
            "--role {named_as}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn a_role_that_resumes_anywhere_resumes_its_box_in_a_new_workspace() {
    let sandbox = Sandbox::new();
    let role = role_dir(
        &sandbox,
        "role",
        &format!("{RUNS_CLAUDE}resume = \"anywhere\"\n"),
    );
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--role", role.to_str().expect("utf-8")]);
    let stdout = stdout(&output);
    assert!(
        stdout.contains(&format!(
            "box: {id} (resumed; last used in {})",
            first.display()
        )),
        "{output:?}"
    );
}

/// No `resume` key means a box per workspace.
#[test]
fn a_role_that_resumes_here_makes_a_new_box_in_a_new_workspace() {
    let sandbox = Sandbox::new();
    let role = role_dir(&sandbox, "role", RUNS_CLAUDE);
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--role", role.to_str().expect("utf-8")]);
    let stdout = stdout(&output);
    assert!(stdout.contains("(new)"), "{output:?}");
    assert!(!stdout.contains(&id), "{output:?}");
}

#[test]
fn naming_a_role_box_from_another_workspace_starts_it_with_its_own_role() {
    let sandbox = Sandbox::new();
    write_manifest(sandbox.workspace(), &Base::nowhere("here"), RUNS_CLAUDE);
    let role = write_manifest(
        &sandbox.path().join("role"),
        &Base::nowhere("role-recipe"),
        RUNS_CLAUDE,
    );
    let first = sandbox.dir("a");
    let (id, _) = sandbox.a_role_box(&first, &role);

    let output = sandbox.wormhole(&["box", "--id", &id]);
    let said = common::said(&output);
    assert!(said.contains("role-recipe"), "{said}");
    assert!(!said.contains("nothing/here"), "{said}");
    assert!(!said.contains("belongs to"), "{said}");
}

#[test]
fn naming_a_box_with_another_role_is_refused() {
    let sandbox = Sandbox::new();
    let alphaca = role_dir(&sandbox, "alphaca", RUNS_CLAUDE);
    let java = role_dir(&sandbox, "java", RUNS_CLAUDE);
    let (id, _) = sandbox.a_role_box(sandbox.workspace(), &alphaca);

    let output = sandbox.wormhole(&["box", "--id", &id, "--role", java.to_str().expect("utf-8")]);
    assert!(!output.status.success(), "{output:?}");
    let refusal = stderr(&output);
    assert!(
        refusal.contains(&wormhole_core::source::dir_source(&alphaca)),
        "{refusal}"
    );
}
