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
    fn a_transfer_the_network_broke_is_tried_again() {
        // connect, reset, empty reply, stall, HTTP/2 stream error
        for status in [7, 56, 52, 28, 92] {
            assert!(worth_another_try(status, "000"), "curl exit {status}");
        }
    }

    #[test]
    fn a_busy_or_failing_server_is_tried_again() {
        for http in ["408", "429", "500", "502", "503", "504"] {
            assert!(worth_another_try(22, http), "HTTP {http}");
        }
    }

    /// A missing file, a wrong address or a refused request stays so.
    #[test]
    fn what_another_try_cannot_change_fails_at_once() {
        assert!(
            !worth_another_try(37, "000"),
            "file:// path that is not there"
        );
        assert!(!worth_another_try(6, "000"), "a host that does not resolve");
        for http in ["401", "403", "404"] {
            assert!(!worth_another_try(22, http), "HTTP {http}");
        }
    }
}
