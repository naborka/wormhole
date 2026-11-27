//! Which failed downloads are worth another try.

/// curl's exit codes for a transfer the network broke: no connection,
/// HTTP/2 framing, a partial file, a stall under `--speed-limit`, a TLS
/// handshake, an empty reply, a send or a receive error, an HTTP/2 stream.
const BROKEN: [i32; 9] = [7, 16, 18, 28, 35, 52, 55, 56, 92];

/// `status` is curl's exit code; `http` is what `--write-out '%{http_code}'`
/// printed, which tells a busy server (408, 429, 5xx) from a refusal.
#[must_use]
pub fn worth_another_try(status: i32, http: &str) -> bool {
    BROKEN.contains(&status)
        || status == 22 && (http == "408" || http == "429" || http.starts_with('5'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failure_another_try_can_change_is_tried_again() {
        let cases = [
            ("the connection failed", 7, "000", true),
            ("the connection was reset", 56, "000", true),
            ("an empty reply", 52, "000", true),
            ("a stall under --speed-limit", 28, "000", true),
            ("an HTTP/2 stream error", 92, "000", true),
            ("a request timeout", 22, "408", true),
            ("too many requests", 22, "429", true),
            ("a server error", 22, "500", true),
            ("a bad gateway", 22, "502", true),
            ("a busy server", 22, "503", true),
            ("a gateway timeout", 22, "504", true),
            ("a file:// path that is not there", 37, "000", false),
            ("a host that does not resolve", 6, "000", false),
            ("unauthorized", 22, "401", false),
            ("forbidden", 22, "403", false),
            ("not found", 22, "404", false),
        ];
        for (case, status, http, again) in cases {
            assert_eq!(worth_another_try(status, http), again, "{case}");
        }
    }
}
