//! The box's trust store: where a trusted host bundle lands, and which
//! variables name it to the clients in the box. Mounting the file is not
//! enough: most TLS clients read it only when told, and Node reads no
//! filesystem store at all.

/// The path a fresh Alpine image already uses, so a client with a compiled-in default finds it.
pub const CA_BUNDLE_IN_BOX: &str = "/etc/ssl/certs/ca-certificates.crt";

/// Not the run box's path: `apk add ca-certificates` writes that file mid-build, and a read-only
/// bind over it breaks the install. Not on the build scratch: an artifact's `into` could name it.
pub const CA_BUNDLE_IN_BUILD: &str = "/run/wormhole-ca.crt";

/// Defaults, not overrides: a manifest that declares one of these names wins.
pub const READERS: [&str; 6] = [
    // Node, so the agent itself: it ships its own roots and reads no OS store.
    // This appends; `--use-openssl-ca` would replace Node's roots.
    "NODE_EXTRA_CA_CERTS",
    // git sets libcurl's CA path only from this. libcurl reads no environment,
    // so `CURL_CA_BUNDLE` and `SSL_CERT_FILE` do nothing for git.
    "GIT_SSL_CAINFO",
    "CARGO_HTTP_CAINFO",
    // Read by OpenSSL, Go, Python's `ssl` and `rustls-native-certs`. `SSL_CERT_DIR`
    // is left out on purpose: OpenSSL trusts the union, and its default is the
    // image's own `/etc/ssl/certs`, so the host's roots add to the image's.
    "SSL_CERT_FILE",
    // Read by the `curl` binary, never by libcurl.
    "CURL_CA_BUNDLE",
    // Python's requests: uses certifi, not the OS store, and ignores `SSL_CERT_FILE`.
    "REQUESTS_CA_BUNDLE",
];

pub fn readers_pointing_at(bundle: &str) -> impl Iterator<Item = (&'static str, String)> {
    READERS.into_iter().map(|name| (name, bundle.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusting_the_host_ca_adds_to_the_images_roots_rather_than_replacing_them() {
        assert!(
            !READERS.contains(&"SSL_CERT_DIR"),
            "naming SSL_CERT_DIR would drop the image's own roots"
        );
    }

    #[test]
    fn the_agents_own_runtime_is_among_them() {
        assert!(READERS.contains(&"NODE_EXTRA_CA_CERTS"), "{READERS:?}");
    }

    #[test]
    fn the_build_bundle_is_not_where_an_artifact_could_land() {
        assert!(
            !std::path::Path::new(CA_BUNDLE_IN_BUILD).starts_with(crate::mount_plan::BUILD_SCRATCH),
            "{CA_BUNDLE_IN_BUILD} is somewhere an artifact could be asked for"
        );
    }

    #[test]
    fn the_two_bundles_never_share_a_path() {
        assert_ne!(CA_BUNDLE_IN_BOX, CA_BUNDLE_IN_BUILD);
    }

    #[test]
    fn no_reader_is_named_twice() {
        let mut names = READERS.to_vec();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "a reader is named twice");
    }
}
