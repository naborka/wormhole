//! What `wormhole secret set` keeps. The answer is typed unseen, so a key
//! pressed there, Esc or an arrow, would land in it unnoticed and reach
//! every box.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::common::sandbox::{Sandbox, write_manifest};
use crate::common::{binary, drive_terminal, on_a_terminal_in_steps};

fn secret_set(config: &Path) -> Command {
    let mut command = binary();
    command
        .env("XDG_CONFIG_HOME", config)
        .args(["secret", "set", "NAME"]);
    command
}

fn store(config: &Path) -> String {
    std::fs::read_to_string(config.join("wormhole/secrets.toml")).unwrap_or_default()
}

#[test]
fn a_key_pressed_at_the_prompt_is_asked_again_not_kept() {
    let temp = tempfile::tempdir().expect("temp dir");

    on_a_terminal_in_steps(
        secret_set(temp.path()),
        &[
            ("NAME (asked once", b"\x1b\x1b\x1b\r"),
            ("control character", b"real\r"),
        ],
    );

    assert_eq!(store(temp.path()), "NAME = \"real\"\n");
}

#[test]
fn a_piped_value_with_a_control_character_is_refused() {
    let temp = tempfile::tempdir().expect("temp dir");
    let mut child = secret_set(temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("wormhole runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"\x1b[A\n")
        .expect("pipe the value");

    let output = child.wait_with_output().expect("wormhole ends");

    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("control character"), "{said}");
    assert_eq!(store(temp.path()), "");
}

/// A multi-line value, a key file say, is a value.
#[test]
fn a_piped_value_keeps_its_inner_line_breaks() {
    let temp = tempfile::tempdir().expect("temp dir");
    let mut child = secret_set(temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("wormhole runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"first\nsecond\n")
        .expect("pipe the value");

    assert!(child.wait().expect("wormhole ends").success());
    let kept = store(temp.path());
    assert!(kept.contains("first\nsecond"), "{kept}");
}

/// A value kept before such answers were refused still sits in the store.
/// A start says so and asks again, and the answer takes its place.
#[test]
fn a_start_asks_again_for_a_kept_key_press() {
    let sandbox = Sandbox::new();
    write_manifest(
        sandbox.workspace(),
        &sandbox.rootfs(),
        "[agent]\nrun = \"claude\"\n[env.KEY]\nask = true\n",
    );
    assert!(sandbox.build().status.success());
    let config = sandbox.config().join("wormhole");
    std::fs::create_dir_all(&config).expect("config home");
    std::fs::write(
        config.join("secrets.toml"),
        "KEY = \"\\u001b\\u001b\\u001b\"\n",
    )
    .expect("secret store");
    let mut start = sandbox.command(&["box"]);
    start.args(["--", "/bin/true"]);

    let (seen, _) = drive_terminal(start, "control character", b"real\r");

    assert!(seen.contains("KEY"), "{seen}");
    assert_eq!(store(sandbox.config()), "KEY = \"real\"\n");
}
