//! The host-side secret store: values asked for once and handed to every
//! box whose manifest asks for them by name. One flat file of
//! `NAME = "value"` lines; the binary reads and writes it.

use std::collections::BTreeMap;

/// An empty value is no value, as in a host environment.
pub type Store = BTreeMap<String, String>;

/// Why `value` cannot be kept, if it cannot. A key pressed at a masked
/// prompt, Esc or an arrow, lands in the answer unseen, and a CLI that
/// writes it into JSON unescaped breaks its own config. Line breaks and
/// tabs can be part of a piped value.
#[must_use]
pub fn refusal(value: &str) -> Option<&'static str> {
    value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        .then_some("it holds a control character, such as Esc or an arrow key")
}

pub fn parse(text: &str) -> Result<Store, String> {
    toml::from_str(text).map_err(|e| format!("the secret store is not valid: {}", e.message()))
}

pub fn to_toml(store: &Store) -> Result<String, String> {
    toml::to_string(store).map_err(|e| format!("cannot serialize the secret store: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_pressed_is_not_a_secret() {
        for (case, value, refused) in [
            ("a token", "ctx7sk-1", false),
            ("a key file's lines", "first\nsecond\r\n", false),
            ("a tab", "a\tb", false),
            ("Esc pressed three times", "\x1b\x1b\x1b", true),
            ("an arrow key", "\x1b[A", true),
            ("a C1 control", "\u{9b}A", true),
        ] {
            assert_eq!(refusal(value).is_some(), refused, "{case}");
        }
    }

    #[test]
    fn the_store_survives_the_toml_round_trip() {
        let store: Store = [("CONTEXT7_API_KEY", "k"), ("SENTRY_TOKEN", "t")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let text = to_toml(&store).expect("serializes");
        assert_eq!(parse(&text).expect("parses"), store);
        assert_eq!(
            parse("").expect("an empty file is an empty store"),
            Store::new()
        );
    }
}
