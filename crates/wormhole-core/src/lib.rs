//! Pure core: every decision, no syscalls, no I/O.

pub mod boxenv;
pub mod ca;
pub mod doctor;
pub mod footprint;
pub mod gc;
pub mod help;
pub mod home;
pub mod launch;
pub mod limits;
pub mod manifest;
pub mod mount_plan;
pub mod paths;
pub mod product;
pub mod recipe;
pub mod registry;
pub mod run;
pub mod secrets;
pub mod seed;
pub mod source;
pub mod spec;
pub mod ssh;
pub mod table;
pub mod terminfo;
pub mod transfer;
pub mod tui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[must_use]
pub fn is_lowercase_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Manifest text must never become shell syntax.
pub(crate) fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Lowercase hex, 64 characters: cache names and digests compare these strings.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod purity {
    #[test]
    fn core_has_no_os_or_io_dependencies() {
        let manifest = include_str!("../Cargo.toml");
        let deps = manifest
            .split("[dependencies]")
            .nth(1)
            .and_then(|rest| rest.split("[dev-dependencies]").next())
            .unwrap_or_default();
        for forbidden in ["libc", "nix", "rustix", "tokio", "async-std"] {
            assert!(
                !deps.contains(forbidden),
                "wormhole-core must stay pure; found {forbidden} in [dependencies]"
            );
        }
    }
}
