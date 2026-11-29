//! `wormhole secret` and the host-side store behind `[env] ask`.

use std::collections::BTreeMap;

use crate::{config_home, fail, replace_file_private, usage};
use wormhole_core::{boxenv, help, manifest, paths};

/// Names print; values never do. `set` reads the value masked from the
/// terminal or from a piped stdin, never from argv: it would land in shell
/// history.
pub(crate) fn secret_cmd(args: &[String]) -> ! {
    let strings: Vec<&str> = args.iter().map(String::as_str).collect();
    match strings.as_slice() {
        ["list"] => {
            let store = read_secrets();
            if store.is_empty() {
                println!("no secrets kept");
            }
            for name in store.keys() {
                println!("{name}");
            }
        }
        ["set", name] => {
            use std::io::IsTerminal;
            let value = if std::io::stdin().is_terminal() {
                prompt_secret(name)
                    .unwrap_or_else(|| fail("no terminal to ask on; pipe the value in instead"))
            } else {
                let mut piped = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut piped)
                    .unwrap_or_else(|e| fail(&format!("cannot read the value: {e}")));
                let value = piped.trim_end_matches(['\r', '\n']).to_owned();
                if let Some(why) = wormhole_core::secrets::refusal(&value) {
                    fail(&format!("{name}: {why}; give the value itself"));
                }
                value
            };
            if value.is_empty() {
                fail("an empty value would keep nothing; give one");
            }
            let mut store = read_secrets();
            store.insert((*name).to_owned(), value);
            write_secrets(&store);
            println!("{name} kept for every box");
        }
        ["remove", name] => {
            let mut store = read_secrets();
            if store.remove(*name).is_none() {
                fail(&format!("no secret {name} is kept"));
            }
            write_secrets(&store);
            println!("{name} removed; the next box that asks for it asks you");
        }
        _ => usage(&help::usage("secret")),
    }
    std::process::exit(0)
}

pub(crate) fn keep_secret(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("an empty value would keep nothing; give one".to_owned());
    }
    let mut store = try_read_secrets()?;
    store.insert(name.to_owned(), value.to_owned());
    try_write_secrets(&store)
}

pub(crate) fn forget_secret(name: &str) -> Result<(), String> {
    let mut store = try_read_secrets()?;
    if store.remove(name).is_none() {
        return Err(format!("no secret {name} is kept"));
    }
    try_write_secrets(&store)
}

pub(crate) fn read_secrets() -> wormhole_core::secrets::Store {
    try_read_secrets().unwrap_or_else(|e| fail(&e))
}

/// The store, for a caller that has somewhere better than the exit to
/// say why it cannot be read: the panel.
pub(crate) fn try_read_secrets() -> Result<wormhole_core::secrets::Store, String> {
    let file = paths::secrets_file(&config_home());
    match std::fs::read_to_string(&file) {
        Ok(text) => wormhole_core::secrets::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

fn write_secrets(store: &wormhole_core::secrets::Store) {
    try_write_secrets(store).unwrap_or_else(|e| fail(&e));
}

fn try_write_secrets(store: &wormhole_core::secrets::Store) -> Result<(), String> {
    let text = wormhole_core::secrets::to_toml(store)?;
    replace_file_private(&paths::secrets_file(&config_home()), text)
}

/// Asks for every `ask` variable still without a value. `Some` is the
/// store with the answers kept in it; `None` when nothing was answered.
/// Off a terminal nothing can ask: the start names the fix and moves on.
pub(crate) fn ask_secrets(
    declared: &BTreeMap<String, manifest::EnvVar>,
    baked: &boxenv::BakedEnv,
    mut store: wormhole_core::secrets::Store,
) -> Option<wormhole_core::secrets::Store> {
    let mut kept = false;
    for name in boxenv::to_ask(declared, baked) {
        if let Some(why) = store
            .get(name)
            .and_then(|kept| wormhole_core::secrets::refusal(kept))
        {
            eprintln!("wormhole: the kept {name} cannot be used, {why}; asking again");
        }
        let Some(value) = prompt_secret(name) else {
            eprintln!(
                "wormhole: {name} has no value and no terminal to ask on; \
                 run `wormhole secret set {name}`"
            );
            continue;
        };
        if value.is_empty() {
            continue;
        }
        store.insert(name.to_owned(), value);
        kept = true;
    }
    if !kept {
        return None;
    }
    write_secrets(&store);
    println!(
        "kept in {} for every box",
        paths::secrets_file(&config_home()).display()
    );
    Some(store)
}

/// Read masked from `/dev/tty`, not stdin, so it works under a pipe.
/// `None`: no terminal, nobody can answer. An empty answer means "not
/// now" and is the caller's to interpret. One that cannot be kept is
/// asked again.
fn prompt_secret(name: &str) -> Option<String> {
    use std::io::Write;
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    loop {
        let value = read_masked(&mut tty, name)?;
        match wormhole_core::secrets::refusal(&value) {
            None => return Some(value),
            Some(why) => {
                let _ = writeln!(tty, "{why}; type the value itself, or nothing to skip");
            }
        }
    }
}

fn read_masked(tty: &mut std::fs::File, name: &str) -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    let _ = write!(
        tty,
        "{name} (asked once, kept for every box; empty skips): "
    );
    let _ = tty.flush();
    let quiet = nix::sys::termios::tcgetattr(&*tty)
        .ok()
        .inspect(|original| {
            let mut masked = original.clone();
            masked.local_flags &= !nix::sys::termios::LocalFlags::ECHO;
            let _ =
                nix::sys::termios::tcsetattr(&*tty, nix::sys::termios::SetArg::TCSANOW, &masked);
        });
    let mut value = String::new();
    let read = BufReader::new(&*tty).read_line(&mut value);
    if let Some(original) = quiet {
        let _ = nix::sys::termios::tcsetattr(&*tty, nix::sys::termios::SetArg::TCSANOW, &original);
    }
    let _ = writeln!(tty);
    read.ok()?;
    Some(value.trim_end_matches(['\r', '\n']).to_owned())
}
