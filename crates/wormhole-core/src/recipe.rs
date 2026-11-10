//! The image recipe: what `[image]` installs, the digest that names the
//! result, and the script that builds it.

use crate::manifest::Image;

/// Everything that changes what a built image contains, which is all of
/// `[image]` and nothing outside it: changing where the box looks for
/// your keys must not force a reinstall.
///
/// The labels are this function's own and deliberately do not track the
/// manifest's key names. The digest answers "what is in this image", and
/// spelling the labels after the keys would throw away every cached image
/// on a rename that installs exactly the same bytes.
#[must_use]
pub fn text(image: &Image) -> String {
    let mut text = format!("rootfs {}\nsha256 {}\n", image.base, image.base_sha256);
    for source in &image.package_sources {
        text.push_str(&format!("repository {source}\n"));
    }
    for package in &image.packages {
        text.push_str(&format!("package {package}\n"));
    }
    for artifact in &image.artifacts {
        text.push_str(&format!(
            "artifact {} {} {}\n",
            artifact.url, artifact.sha256, artifact.into
        ));
    }
    for line in &image.build {
        text.push_str(&format!("setup {line}\n"));
    }
    text
}

/// The image's whole identity: same digest, same image, reused; changed
/// digest, new build. One body, so no caller can compose the key another
/// way.
#[must_use]
pub fn digest(image: &Image) -> String {
    crate::sha256_hex(text(image).as_bytes())
}

/// Every digest the store keeps on this recipe's behalf: the image it
/// builds to, the base rootfs it starts from, and every artifact it pins.
///
/// The store names all three by digest (`images/<recipe>`,
/// `bases/<sha256>`, `artifacts/<sha256>`), so this one list decides which
/// of them a recipe keeps alive, and nothing has to maintain a
/// back-pointer.
#[must_use]
pub fn referenced_digests(image: &Image) -> Vec<String> {
    let mut digests = vec![digest(image), image.base_sha256.clone()];
    digests.extend(
        image
            .artifacts
            .iter()
            .map(|artifact| artifact.sha256.clone()),
    );
    digests
}

/// The shell script that turns a base into the image: package sources
/// first, then packages, then the manifest's own build lines, stopping at
/// the first failure. `None` when the recipe has no source, package or
/// build line to write.
#[must_use]
pub fn build_script(image: &Image) -> Option<String> {
    let mut steps = String::new();
    if !image.package_sources.is_empty() {
        steps.push_str("mkdir -p /etc/apk\n: > /etc/apk/repositories\n");
        for source in &image.package_sources {
            steps.push_str(&format!("echo {source} >> /etc/apk/repositories\n"));
        }
    }
    if !image.packages.is_empty() {
        steps.push_str(&step(&format!(
            "apk add --no-cache {}",
            image.packages.join(" ")
        )));
        steps.push_str(&assert_trust_store());
    }
    for line in &image.build {
        steps.push_str(&step(line));
    }
    (!steps.is_empty()).then(|| format!("set -eu\n{steps}"))
}

/// One step, said before it runs. A shell under `set -eu` dies without
/// naming the command, so the last line printed is the step that failed.
fn step(line: &str) -> String {
    format!("{}{line}\n", say(line))
}

fn say(message: &str) -> String {
    format!(
        "echo {} >&2\n",
        crate::shell_quote(&format!("wormhole: {message}"))
    )
}

/// Refuses an image whose trust store `apk` left unusable.
///
/// Alpine's `ca-certificates` trigger is `update-ca-certificates` with
/// its output discarded and `exit 0` after it, so a bundle it failed to
/// write is still reported as a successful install. Every https fetch in
/// the build then fails with a verify error that names no cause.
///
/// A bundle that is absent is not judged: nothing claimed there would be
/// one. Only one that exists and holds no certificate is a failure.
fn assert_trust_store() -> String {
    let bundle = crate::ca::CA_BUNDLE_IN_BOX;
    let refusal = say("the packages left an empty CA store; \
         nothing in this image can verify a certificate");
    format!(
        "if [ -e {bundle} ] && ! grep -q 'BEGIN CERTIFICATE' {bundle}; then\n\
         \x20 {refusal}\
         \x20 exit 1\n\
         fi\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Artifact;

    const BASE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const PINNED: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    fn bare() -> Image {
        Image {
            base: "https://example.test/rootfs.tar.gz".to_owned(),
            base_sha256: BASE.to_owned(),
            package_sources: Vec::new(),
            packages: Vec::new(),
            build: Vec::new(),
            artifacts: Vec::new(),
        }
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn artifact(sha256: &str) -> Artifact {
        Artifact {
            url: "u".to_owned(),
            sha256: sha256.to_owned(),
            into: "/tmp/f".to_owned(),
        }
    }

    /// What `wormhole gc` needs to prove a built thing is still wanted:
    /// the three things the store keeps for one recipe.
    #[test]
    fn a_recipe_names_every_digest_the_store_keeps_for_it() {
        let image = Image {
            build: list(&["true"]),
            artifacts: vec![artifact(PINNED)],
            ..bare()
        };
        assert_eq!(
            referenced_digests(&image),
            [digest(&image), BASE.to_owned(), PINNED.to_owned()]
        );
    }

    /// The digest names what is in the image, so a manifest that installs
    /// the same bytes must keep the same digest however its keys are
    /// spelled. A rename that moved this text would silently orphan every
    /// image on every host.
    #[test]
    fn the_recipe_text_does_not_move_when_a_key_is_renamed() {
        let image = Image {
            base: "u".to_owned(),
            package_sources: list(&["s"]),
            packages: list(&["p"]),
            build: list(&["b"]),
            artifacts: vec![artifact(PINNED)],
            ..bare()
        };
        assert_eq!(
            text(&image),
            format!(
                "rootfs u\nsha256 {BASE}\nrepository s\npackage p\n\
                 artifact u {PINNED} /tmp/f\nsetup b\n"
            )
        );
    }

    #[test]
    fn the_recipe_changes_when_an_installed_thing_changes() {
        let one = Image {
            packages: list(&["git"]),
            ..bare()
        };
        let two = Image {
            packages: list(&["git", "curl"]),
            ..bare()
        };
        assert_ne!(digest(&one), digest(&two));
    }

    /// An artifact is installed bytes, so its digest is in the recipe and
    /// not just its URL: two files at one address are two images.
    #[test]
    fn two_files_at_one_address_are_two_images() {
        let with = |sha256| Image {
            build: list(&["true"]),
            artifacts: vec![artifact(sha256)],
            ..bare()
        };
        assert_ne!(digest(&with(BASE)), digest(&with(PINNED)));
    }

    #[test]
    fn nothing_to_install_means_no_script() {
        assert_eq!(build_script(&bare()), None);
    }

    /// The digest names the sources, so the build has to write them: a
    /// recipe that differs from the bare base only in its digest would be
    /// one image under two names.
    #[test]
    fn package_sources_alone_are_written_because_the_digest_names_them() {
        let sourced = Image {
            package_sources: list(&["http://cdn.test/main"]),
            ..bare()
        };
        assert_ne!(digest(&sourced), digest(&bare()));
        let script = build_script(&sourced).expect("script");
        assert!(
            script.contains("echo http://cdn.test/main >> /etc/apk/repositories\n"),
            "{script}"
        );
        assert!(!script.contains("apk add"), "{script}");
    }

    #[test]
    fn the_script_writes_package_sources_then_installs_then_builds() {
        let image = Image {
            package_sources: list(&["http://cdn.test/main"]),
            packages: list(&["nodejs", "npm"]),
            build: list(&["npm i -g claude"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let sources = script.find("/etc/apk/repositories").expect("sources");
        let install = script.find("apk add").expect("install");
        let build = script.find("npm i -g claude").expect("build");
        assert!(script.starts_with("set -eu\n"), "{script}");
        assert!(sources < install && install < build, "{script}");
        assert!(script.contains("apk add --no-cache nodejs npm"), "{script}");
    }

    #[test]
    fn every_step_says_itself_before_it_runs() {
        let image = Image {
            packages: list(&["git"]),
            build: list(&["npm i -g claude"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let said = script.find("wormhole: npm i -g claude").expect("announced");
        let ran = script.find("\nnpm i -g claude\n").expect("ran");
        assert!(said < ran, "{script}");
        assert!(script.contains("wormhole: apk add"), "{script}");
    }

    #[test]
    fn an_empty_trust_store_stops_the_build_where_apk_would_not() {
        let image = Image {
            packages: list(&["ca-certificates"]),
            build: list(&["wget https://x.test/f"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let checked = script.find(crate::ca::CA_BUNDLE_IN_BOX).expect("checked");
        let fetched = script.find("wget https://x.test/f\n").expect("fetch");
        assert!(checked < fetched, "{script}");
        assert!(script.contains("BEGIN CERTIFICATE"), "{script}");
    }

    /// A recipe that installs nothing has no store to judge, and must not
    /// grow a check that can only fail.
    #[test]
    fn a_recipe_that_installs_no_package_checks_no_store() {
        let image = Image {
            build: list(&["true"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        assert!(!script.contains("BEGIN CERTIFICATE"), "{script}");
    }
}
