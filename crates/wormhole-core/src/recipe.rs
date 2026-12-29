//! The image recipe: what `[image]` installs, the digest that names the
//! result, and the script that builds it.

use crate::manifest::Image;

/// Packages every image gets as soon as it installs anything with pacman.
/// `base` turns Arch's bootstrap into a working system; `openssh` is the
/// client the box's SSH grants need. A role cannot lose either by
/// forgetting it, and a manifest that lists one still installs it once.
pub const BASELINE: &[&str] = &["base", "openssh"];

/// What pacman installs: the baseline, then the manifest's packages, once
/// each. Empty when the recipe installs nothing, so a rootfs that names no
/// source and no package is left as it is.
#[must_use]
pub fn packages(image: &Image) -> Vec<&str> {
    if image.packages.is_empty() && image.package_sources.is_empty() {
        return Vec::new();
    }
    let mut names = BASELINE.to_vec();
    for package in &image.packages {
        if !names.contains(&package.as_str()) {
            names.push(package);
        }
    }
    names
}

/// The digest's input: all of `[image]`, plus the baseline every image
/// that installs packages gets. The labels are this function's own, not
/// the manifest's key names: renaming one would orphan every cached image.
#[must_use]
pub fn text(image: &Image) -> String {
    let mut text = format!("rootfs {}\nsha256 {}\n", image.base, image.base_sha256);
    for source in &image.package_sources {
        text.push_str(&format!("repository {source}\n"));
    }
    for cache in &image.package_caches {
        text.push_str(&format!("cache {cache}\n"));
    }
    for package in packages(image) {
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

#[must_use]
pub fn digest(image: &Image) -> String {
    crate::sha256_hex(text(image).as_bytes())
}

/// What a recipe keeps alive in the store: its image (`images/<recipe>`),
/// its base (`bases/<sha256>`) and each artifact (`artifacts/<sha256>`).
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

const MIRRORLIST: &str = "/etc/pacman.d/mirrorlist";

/// `None` when the recipe has no source, package or build line.
#[must_use]
pub fn build_script(image: &Image) -> Option<String> {
    let mut steps = String::new();
    if !image.package_sources.is_empty() {
        steps.push_str(&format!(": > {MIRRORLIST}\n"));
        let caches = image.package_caches.iter().map(|url| ("CacheServer", url));
        let sources = image.package_sources.iter().map(|url| ("Server", url));
        for (kind, url) in caches.chain(sources) {
            let line = crate::shell_quote(&format!("{kind} = {url}"));
            steps.push_str(&format!("echo {line} >> {MIRRORLIST}\n"));
        }
    }
    let packages = packages(image);
    if !packages.is_empty() {
        // Arch's bootstrap carries the keys but no keyring to check with.
        steps.push_str(&step("pacman-key --init"));
        steps.push_str(&step("pacman-key --populate"));
        steps.push_str(&install(&packages));
        steps.push_str(&assert_trust_store());
    }
    for line in &image.build {
        steps.push_str(&step(line));
    }
    (!steps.is_empty()).then(|| format!("set -eu\n{steps}"))
}

/// The keyring first, as Arch advises: a bootstrap older than the sources'
/// day lacks newer packagers' keys. Then `-uu` moves every package already
/// there to that day, back as well as forward, so only the sources' date
/// decides versions. Downloads stay in the build scratch: the image keeps
/// none, and a run after a stall keeps what the last one fetched.
/// `--disable-sandbox`: the build box maps one uid, so pacman's downloader
/// cannot switch to a user of its own, and the build box is the sandbox.
/// `--disable-download-timeout`: a TLS gateway that scans files sends one
/// byte, then holds the rest past pacman's 10 s stall limit. Connect timeout stays.
fn install(packages: &[&str]) -> String {
    let cache = format!("{}/pacman", crate::mount_plan::BUILD_SCRATCH);
    let flags = format!(
        "--noconfirm --needed --noprogressbar --disable-sandbox --disable-download-timeout \
         --cachedir {cache}"
    );
    let names: Vec<String> = packages
        .iter()
        .map(|name| crate::shell_quote(name))
        .collect();
    let pacman = format!(
        "pacman -Sy {flags} archlinux-keyring && pacman -Suu {flags} {}",
        names.join(" ")
    );
    format!(
        "mkdir -p {cache}\n{}{}tries=1\nuntil {pacman}; do\n\
         \x20 [ \"$tries\" -lt 3 ] || exit 1\n\
         \x20 sleep $((tries * 5))\n\
         \x20 tries=$((tries + 1))\n\
         \x20 {}done\n{}",
        trust_host_bundle(),
        say(&pacman),
        say("pacman failed; again, as the archive stalls now and then"),
        forget_host_bundle(),
    )
}

/// pacman reads only the store its libcurl was built with, so a host bundle
/// the build was given joins that store while pacman downloads.
fn trust_host_bundle() -> String {
    let (bundle, anchor) = (
        crate::ca::CA_BUNDLE_IN_BUILD,
        crate::ca::HOST_ANCHOR_IN_BUILD,
    );
    format!(
        "if [ -e {bundle} ]; then\n  {}  cp {bundle} {anchor}\n  update-ca-trust extract\nfi\n",
        say("pacman trusts the host CA bundle while it downloads")
    )
}

/// The image keeps none of the host's roots: a run box gets them again
/// from `host_ca` on every start.
fn forget_host_bundle() -> String {
    let anchor = crate::ca::HOST_ANCHOR_IN_BUILD;
    format!("if [ -e {anchor} ]; then\n  rm {anchor}\n  update-ca-trust extract\nfi\n")
}

/// Said before it runs: a shell under `set -eu` dies without naming the command.
fn step(line: &str) -> String {
    format!("{}{line}\n", say(line))
}

fn say(message: &str) -> String {
    format!(
        "echo {} >&2\n",
        crate::shell_quote(&format!("wormhole: {message}"))
    )
}

/// A pacman hook that runs after the install cannot abort it, so a bundle
/// `update-ca-trust` failed to write passes as installed. An absent bundle
/// is not judged; only one holding no certificate fails.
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
            package_caches: Vec::new(),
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

    #[test]
    fn the_recipe_text_does_not_move_when_a_key_is_renamed() {
        let image = Image {
            base: "u".to_owned(),
            package_sources: list(&["s"]),
            package_caches: list(&["c"]),
            packages: list(&["p"]),
            build: list(&["b"]),
            artifacts: vec![artifact(PINNED)],
            ..bare()
        };
        assert_eq!(
            text(&image),
            format!(
                "rootfs u\nsha256 {BASE}\nrepository s\ncache c\n\
                 package base\npackage openssh\npackage p\n\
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

    #[test]
    fn nothing_to_install_means_no_script() {
        assert_eq!(build_script(&bare()), None);
    }

    const SOURCE: &str = "https://a.test/repos/2026/11/25/$repo/os/$arch";
    const CACHE: &str = "https://mirror.test/$repo/os/$arch";

    /// pacman asks a cache server first, and only for packages: the day's
    /// list still comes from the source, so the day still decides versions.
    #[test]
    fn a_package_cache_is_asked_first_and_only_for_packages() {
        let image = Image {
            package_sources: list(&[SOURCE]),
            package_caches: list(&[CACHE]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let cache = script
            .find(&format!(
                "echo 'CacheServer = {CACHE}' >> /etc/pacman.d/mirrorlist\n"
            ))
            .expect("the cache is written");
        let source = script
            .find(&format!("echo 'Server = {SOURCE}'"))
            .expect("the source is written");
        assert!(cache < source, "{script}");
    }

    #[test]
    fn package_sources_alone_install_the_baseline() {
        let sourced = Image {
            package_sources: list(&[SOURCE]),
            ..bare()
        };
        assert_ne!(digest(&sourced), digest(&bare()));
        let script = build_script(&sourced).expect("script");
        // Quoted: `$repo` and `$arch` are pacman's to fill in, not the shell's.
        assert!(
            script.contains(&format!(
                "echo 'Server = {SOURCE}' >> /etc/pacman.d/mirrorlist\n"
            )),
            "{script}"
        );
        assert!(script.contains(" 'base' 'openssh';"), "{script}");
    }

    /// SSH grants need a client whether or not the role names one, and a
    /// manifest that does name it installs it once.
    #[test]
    fn every_image_that_installs_gets_the_baseline_once() {
        let image = Image {
            package_sources: list(&[SOURCE]),
            packages: list(&["git", "base"]),
            ..bare()
        };
        assert_eq!(packages(&image), ["base", "openssh", "git"]);
        let script = build_script(&image).expect("script");
        assert!(script.contains(" 'base' 'openssh' 'git';"), "{script}");
    }

    #[test]
    fn an_image_that_installs_nothing_gets_no_baseline() {
        assert!(packages(&bare()).is_empty());
        assert_eq!(build_script(&bare()), None);
    }

    #[test]
    fn the_script_writes_package_sources_trusts_their_keys_installs_then_builds() {
        let image = Image {
            package_sources: list(&[SOURCE]),
            packages: list(&["nodejs", "npm"]),
            build: list(&["npm i -g claude"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let sources = script.find("/etc/pacman.d/mirrorlist").expect("sources");
        let keys = script.find("pacman-key --init").expect("keyring");
        let install = script.find("pacman -Suu").expect("install");
        let build = script.find("npm i -g claude").expect("build");
        assert!(script.starts_with("set -eu\n"), "{script}");
        assert!(
            sources < keys && keys < install && install < build,
            "{script}"
        );
        assert!(script.contains(" 'nodejs' 'npm';"), "{script}");
    }

    #[test]
    fn a_package_is_one_word_to_the_shell() {
        let image = Image {
            packages: list(&["python>=3.13", "it's"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        assert!(script.contains(r" 'python>=3.13' 'it'\''s';"), "{script}");
    }

    #[test]
    fn the_install_line_carries_each_fix() {
        let image = Image {
            packages: list(&["git"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let cache = format!("--cachedir {}/", crate::mount_plan::BUILD_SCRATCH);
        for (case, shown_by) in [
            (
                "downloaded packages stay in the build scratch",
                cache.as_str(),
            ),
            (
                "the archive is one server and stalls now and then: tried again",
                "until pacman -Sy ",
            ),
            ("a bounded number of times", "-lt 3 ] || exit 1"),
            ("waiting longer each time", "sleep $((tries * 5))"),
            (
                "the build box maps one uid: pacman downloads without a user of its own",
                " --disable-sandbox ",
            ),
            (
                "a scanning TLS gateway holds a file past pacman's 10 s stall limit",
                " --disable-download-timeout ",
            ),
        ] {
            assert!(script.contains(shown_by), "{case}: {script}");
        }
    }

    /// A bootstrap older than the sources' day lacks the keys of newer
    /// packagers; Arch's own answer is to move the keyring first.
    #[test]
    fn the_keyring_moves_before_anything_it_must_verify() {
        let image = Image {
            packages: list(&["git"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let keyring = script
            .find("pacman -Sy --noconfirm --needed --noprogressbar --disable-sandbox")
            .expect("keyring moved");
        let rest = script.find("pacman -Suu").expect("the rest moved");
        assert!(keyring < rest, "{script}");
        assert!(script.contains(" archlinux-keyring &&"), "{script}");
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
        assert!(script.contains("wormhole: pacman -Sy "), "{script}");
    }

    #[test]
    fn an_empty_trust_store_stops_the_build_where_the_package_would_not() {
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

    #[test]
    fn a_recipe_that_installs_no_package_checks_no_store() {
        let image = Image {
            build: list(&["true"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        assert!(!script.contains("BEGIN CERTIFICATE"), "{script}");
        assert!(
            !script.contains(crate::ca::HOST_ANCHOR_IN_BUILD),
            "{script}"
        );
    }

    /// pacman's libcurl reads only the store it was built with, never the
    /// variables that point the build's other clients at the host bundle.
    #[test]
    fn pacman_trusts_the_host_bundle_only_while_it_downloads() {
        let image = Image {
            packages: list(&["git"]),
            build: list(&["true"]),
            ..bare()
        };
        let script = build_script(&image).expect("script");
        let (bundle, anchor) = (
            crate::ca::CA_BUNDLE_IN_BUILD,
            crate::ca::HOST_ANCHOR_IN_BUILD,
        );
        let given = script
            .find(&format!("if [ -e {bundle} ]; then\n"))
            .expect("only a bundle the build was given");
        let joined = script
            .find(&format!(
                "  cp {bundle} {anchor}\n  update-ca-trust extract\n"
            ))
            .expect("joins the store");
        let fetched = script.find("until pacman -Sy ").expect("fetch");
        let left = script
            .find(&format!("rm {anchor}\n  update-ca-trust extract\n"))
            .expect("and leaves it");
        let checked = script.find("BEGIN CERTIFICATE").expect("checked");
        let built = script.find("\ntrue\n").expect("build");
        assert!(
            given < joined
                && joined < fetched
                && fetched < left
                && left < checked
                && checked < built,
            "{script}"
        );
    }
}
