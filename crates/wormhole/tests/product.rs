//! Which product a start runs when the role offers more than one.
//!
//! `--run` names one. A terminal without it picks. Off a terminal a new
//! box refuses rather than guessing; a kept box resumes the product it
//! already runs.

use std::path::Path;

use wormhole_core::source;

mod common;
use common::sandbox::{Base, Sandbox, write_manifest};
use common::{a_record, drive_terminal, on_a_refused_terminal, said};

/// A sandbox, and beside its workspace a role that runs `run`: one quoted
/// name, or a list of them. Returns the role as `--role` takes it.
fn offering(run: &str) -> (Sandbox, String) {
    let sandbox = Sandbox::new();
    let role = write_manifest(
        &sandbox.path().join("role"),
        &Base::nowhere("here"),
        &format!("[agent]\nrun = {run}\n"),
    );
    (sandbox, role.display().to_string())
}

/// Several products and no `--run` is a question. Off a terminal nobody
/// can answer, so a new box refuses rather than opening a claude home
/// because that name came first.
#[test]
fn a_new_box_off_a_terminal_refuses_to_guess_the_product() {
    let (sandbox, role) = offering("[\"claude\", \"grok\"]");

    let output = sandbox.wormhole(&["box", "--role", &role, "--new"]);
    assert!(!output.status.success(), "{}", said(&output));
    let said = said(&output);
    assert!(
        said.contains("this role runs claude, grok; pass --run claude|grok"),
        "{said}"
    );
    assert!(
        !sandbox.data().join("wormhole/homes").exists(),
        "a home survived a refusal"
    );
}

/// `--run` is the answer a script gives, so a start that names the
/// product is not a question.
#[test]
fn naming_the_product_skips_the_question() {
    let (sandbox, role) = offering("[\"claude\", \"grok\"]");

    let output = sandbox.wormhole(&["box", "--role", &role, "--run", "grok", "--new"]);
    let said = said(&output);
    assert!(!said.contains("pass --run"), "{said}");
    assert!(said.contains("(new)"), "{said}");
}

/// One product is not a choice. A start that would have asked for a list
/// of one must not refuse as if the list were several.
#[test]
fn a_single_product_is_not_a_question() {
    let (sandbox, role) = offering("\"claude\"");

    let output = sandbox.wormhole(&["box", "--role", &role, "--new"]);
    let said = said(&output);
    assert!(!said.contains("pass --run"), "{said}");
    assert!(said.contains("(new)"), "{said}");
}

/// A kept grok box is still that box when the next start names no
/// product. Guessing claude would make a second home and call it
/// continuity.
#[test]
fn a_bare_start_resumes_the_product_the_box_already_runs() {
    let (sandbox, role) = offering("[\"claude\", \"grok\"]");
    let id = sandbox.box_id(0);
    let mut record = a_record(sandbox.workspace(), &id, None);
    record.agent = Some("grok".to_owned());
    record.role = Some(role.clone());
    record.source = Some(source::dir_source(Path::new(&role)));
    let home = sandbox.keep(&record);

    let output = sandbox.start(&["--role", &role]);
    let said = said(&output);
    assert!(said.contains(&format!("box: {id} (resumed)")), "{said}");
    assert!(!said.contains("pass --run"), "{said}");
    assert!(!said.contains("run as:"), "{said}");
    let kept = sandbox.record_of(&home);
    assert_eq!(kept.agent.as_deref(), Some("grok"));
}

/// The same list the panel's `n` already shows. `q` backs out, and the
/// refusal names `--run` so the next start can skip the question.
#[test]
fn a_terminal_picks_the_product_and_q_backs_out() {
    let (sandbox, role) = offering("[\"claude\", \"grok\"]");

    let seen = on_a_refused_terminal(
        sandbox.command(&["box", "--role", &role, "--new"]),
        "run as:",
        b"q",
    );
    assert!(seen.contains("claude"), "{seen}");
    assert!(seen.contains("grok"), "{seen}");
    assert!(seen.contains("pass --run"), "{seen}");
    assert!(
        !sandbox.data().join("wormhole/homes").exists(),
        "a home survived a cancelled pick"
    );
}

/// Down then enter is grok on a list that starts with claude. The pick
/// is what this start binds; a fetch that then fails is later.
#[test]
fn a_terminal_start_binds_the_product_that_was_picked() {
    let (sandbox, role) = offering("[\"claude\", \"grok\"]");

    let (seen, _status) = drive_terminal(
        sandbox.command(&["box", "--role", &role, "--new"]),
        "run as:",
        b"j\r",
    );
    assert!(seen.contains("> grok"), "{seen}");
    assert!(seen.contains("(new)"), "{seen}");
    assert!(!seen.contains("pass --run"), "{seen}");
}
