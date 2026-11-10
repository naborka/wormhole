//! The exit codes the help page promises: 0 did it, 1 refused and said
//! why, 2 the command was wrong.

mod common;

fn code(args: &[&str]) -> Option<i32> {
    let temp = tempfile::tempdir().expect("temp dir");
    common::binary()
        .args(args)
        .current_dir(temp.path())
        .env("XDG_DATA_HOME", temp.path().join("data"))
        .output()
        .expect("wormhole should spawn")
        .status
        .code()
}

#[test]
fn a_refusal_exits_one_whichever_command_refuses() {
    for refused in [
        &["box"][..],
        &["build"],
        &["attach", "nothing"],
        &["stop", "nothing"],
        &["remove", "nothing"],
        &["reset", "nothing"],
        &["rename", "nothing", "other"],
        &["ps", "nothing"],
        &["role", "remove", "nothing"],
        &["role", "show", "nothing"],
        &["secret", "remove", "NOTHING"],
    ] {
        assert_eq!(code(refused), Some(1), "{refused:?}");
    }
}

#[test]
fn a_command_typed_wrong_exits_two() {
    for wrong in [
        &["frobnicate"][..],
        &["box", "--bogus"],
        &["build", "--id", "x"],
        &["ps", "--bogus"],
        &["attach"],
        &["stop"],
        &["remove"],
        &["reset"],
        &["rename", "only-one"],
        &["gc", "--bogus"],
        &["role"],
        &["secret"],
        &["init", "extra"],
    ] {
        assert_eq!(code(wrong), Some(2), "{wrong:?}");
    }
}

#[test]
fn what_was_asked_for_exits_zero() {
    for asked in [
        &["help"][..],
        &["version"],
        &["ps"],
        &["gc"],
        &["role", "list"],
    ] {
        assert_eq!(code(asked), Some(0), "{asked:?}");
    }
}
