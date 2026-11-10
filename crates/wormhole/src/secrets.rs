//! `wormhole secret` and the host-side store behind `[env] ask`.

use std::collections::BTreeMap;

use crate::{config_home, fail, replace_file_private, usage};
use wormhole_core::{boxenv, help, manifest, paths};

/// `wormhole secret list|set|remove`: the host-side store of values a
/// manifest's `ask` fills once. Names print; values never do. `set` reads
/// the value masked from the terminal, or from a piped stdin — never from
/// argv, where it would land in shell history.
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
                piped.trim_end_matches(['\r', '\n']).to_owned()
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

/// Keeps a value for every box, without exiting. The same store
/// `wormhole secret set` writes, so the panel and the command cannot
/// disagree about what is kept.
pub(crate) fn keep_secret(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("an empty value would keep nothing; give one".to_owned());
    }
    let mut store = read_secrets();
    store.insert(name.to_owned(), value.to_owned());
    write_secrets(&store);
    Ok(())
}

/// Forgets one. The next box whose recipe asks for it asks you again.
pub(crate) fn forget_secret(name: &str) -> Result<(), String> {
    let mut store = read_secrets();
    if store.remove(name).is_none() {
        return Err(format!("no secret {name} is kept"));
    }
    write_secrets(&store);
    Ok(())
}

/// The host-side secret store, absent file meaning empty store.
pub(crate) fn read_secrets() -> wormhole_core::secrets::Store {
    let file = paths::secrets_file(&config_home());
    match std::fs::read_to_string(&file) {
        Ok(text) => wormhole_core::secrets::parse(&text).unwrap_or_else(|e| fail(&e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => fail(&format!("cannot read {}: {e}", file.display())),
    }
}

fn write_secrets(store: &wormhole_core::secrets::Store) {
    let text = wormhole_core::secrets::to_toml(store).unwrap_or_else(|e| fail(&e));
    replace_file_private(&paths::secrets_file(&config_home()), text).unwrap_or_else(|e| fail(&e));
}

/// Asks for every `ask` variable still without a value, once ever: the
/// answer goes to the host-side store, so every later box — any role,
/// any workspace — already has it. Off a terminal nothing can ask, so
/// the start says what would fill the gap and moves on.
pub(crate) fn ask_secrets(
    declared: &BTreeMap<String, manifest::EnvVar>,
    baked: &boxenv::BakedEnv,
    mut store: wormhole_core::secrets::Store,
) -> Option<wormhole_core::secrets::Store> {
    let mut kept = false;
    for name in boxenv::to_ask(declared, baked) {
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

/// One masked line read from the terminal itself, not stdin: `/dev/tty`
/// is what makes this work under a pipe, and its absence is what makes
/// "no terminal" true. `None` means nobody can answer; an empty answer
/// means "not now" and is the caller's to interpret.
fn prompt_secret(name: &str) -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    let _ = write!(
        tty,
        "{name} (asked once, kept for every box; empty skips): "
    );
    let _ = tty.flush();
    let quiet = nix::sys::termios::tcgetattr(&tty).ok().inspect(|original| {
        let mut masked = original.clone();
        masked.local_flags &= !nix::sys::termios::LocalFlags::ECHO;
        let _ = nix::sys::termios::tcsetattr(&tty, nix::sys::termios::SetArg::TCSANOW, &masked);
    });
    let mut value = String::new();
    let read = BufReader::new(&tty).read_line(&mut value);
    if let Some(original) = quiet {
        let _ = nix::sys::termios::tcsetattr(&tty, nix::sys::termios::SetArg::TCSANOW, &original);
    }
    let _ = writeln!(tty);
    read.ok()?;
    Some(value.trim_end_matches(['\r', '\n']).to_owned())
}
