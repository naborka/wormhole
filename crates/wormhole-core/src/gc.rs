//! What in the data home can be given back. The walking and the deleting
//! are the binary's; the verdict and the report are decided here. The one
//! rule: wormhole deletes only what it can prove is dead. Anything whose
//! references are not recorded is reported and never removed.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
    pub verdict: Verdict,
    /// The claim to hold while this is removed: a box's for its home, a build's
    /// for a half-built tree.
    pub guard: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Proven finished with. What a bare `--delete` takes.
    Dead(String),
    /// In use, or claimed by something still running. Never taken.
    Live(String),
    /// Proven that no box on this host starts from it. Weaker than dead: taken
    /// only with `--unreferenced`.
    Unreferenced(String),
    /// A recipe could not be read, so nothing proves it either way. Reported, never taken.
    Unproven(String),
}

/// The columns [`Item::cells`] fills, for a listing that titles them.
pub const COLUMNS: [&str; 3] = ["WHAT", "SIZE", "PATH"];

/// What a listing of a data home with nothing in it says.
pub const EMPTY: &str = "nothing in the data home yet";

impl Item {
    /// One row of a listing of the store: `wormhole gc` and the store tab
    /// both draw this.
    #[must_use]
    pub fn cells(&self) -> Vec<String> {
        vec![
            self.verdict.word().to_owned(),
            Bytes(self.bytes).to_string(),
            self.path.display().to_string(),
        ]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sweep {
    /// Remove what the scan proved dead. Off: a bare `gc` only looks.
    pub delete: bool,
    /// Also remove what no box on this host starts from.
    pub unreferenced: bool,
}

impl Verdict {
    pub fn taken_by(&self, sweep: Sweep) -> bool {
        match self {
            Verdict::Dead(_) => true,
            Verdict::Unreferenced(_) => sweep.unreferenced,
            Verdict::Live(_) | Verdict::Unproven(_) => false,
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Verdict::Dead(r)
            | Verdict::Live(r)
            | Verdict::Unreferenced(r)
            | Verdict::Unproven(r) => r,
        }
    }

    pub fn word(&self) -> &'static str {
        match self {
            Verdict::Dead(_) => "dead",
            Verdict::Live(_) => "live",
            Verdict::Unreferenced(_) => "unreferenced",
            Verdict::Unproven(_) => "unproven",
        }
    }
}

/// For an image, a base or an artifact. `referenced` is every digest named by
/// a recipe some box here starts from; `complete` is whether all of those
/// recipes could be read. An incomplete answer proves nothing.
pub fn built_verdict(
    digest: &str,
    referenced: &std::collections::BTreeSet<String>,
    complete: bool,
    what: &str,
) -> Verdict {
    if referenced.contains(digest) {
        return Verdict::Live(format!("a box on this host starts from this {what}"));
    }
    if complete {
        Verdict::Unreferenced(format!("no box on this host starts from this {what}"))
    } else {
        Verdict::Unproven(format!(
            "a box's recipe could not be read, so nothing can prove this {what} unreferenced"
        ))
    }
}

/// For a checkout or the approval beside it. `pinned` is every commit a role
/// here is pinned to; `complete` is whether every pin could be read.
pub fn checkout_verdict(
    commit: &str,
    pinned: &std::collections::BTreeSet<String>,
    complete: bool,
) -> Verdict {
    if pinned.contains(commit) {
        Verdict::Live("a role on this host is pinned to this commit".to_owned())
    } else if complete {
        Verdict::Unreferenced("no role on this host is pinned to this commit".to_owned())
    } else {
        Verdict::Unproven(
            "a role's pin could not be read, so nothing can prove this commit unreferenced"
                .to_owned(),
        )
    }
}

/// `building`: whether that build's claim is held now. Unheld, the build died.
pub fn partial_verdict(building: bool, what: &str) -> Verdict {
    if building {
        Verdict::Live(format!("this {what} is being built now"))
    } else {
        Verdict::Dead(format!("a build of this {what} that never finished"))
    }
}

/// `stem` is the lock's file stem, `kept` the key of every kept home. `rm`
/// leaves its lock behind on purpose: unlinking a held lock would let another
/// start take a second one for the same box. A build claim is never taken:
/// unlinked while held, the next builder locks a new file.
pub fn lock_verdict(stem: &str, kept: &std::collections::BTreeSet<String>) -> Verdict {
    if crate::paths::is_build_lock(stem) {
        return Verdict::Live("a build's claim, never a box's".to_owned());
    }
    kept_verdict(stem, kept)
}

/// For a lock or a record: without a kept home there is no box left.
pub fn kept_verdict(stem: &str, kept: &std::collections::BTreeSet<String>) -> Verdict {
    if kept.contains(stem) {
        Verdict::Live("the box it belongs to is still kept".to_owned())
    } else {
        Verdict::Dead("the box it belonged to is gone".to_owned())
    }
}

/// Who can still start a kept box, as far as its recipe could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recipe {
    /// Resumed only where it has run: a role that says so, or a box made
    /// from its workspace's own manifest.
    Here,
    /// A role that lets any workspace resume its box.
    Anywhere,
    /// A role whose directory, named here, is gone.
    Gone(String),
    /// A role that could not be read.
    Unread,
}

/// `read` is the box's manifest when it could be read; `exists` says whether
/// a path is still there.
pub fn recipe(
    record: &crate::home::Record,
    read: Option<&crate::manifest::Manifest>,
    exists: impl Fn(&Path) -> bool,
) -> Recipe {
    if record.role.is_none() && record.source.is_none() {
        return Recipe::Here;
    }
    if let Some(dir) = record.source.as_deref().and_then(crate::source::dir_of)
        && !exists(Path::new(dir))
    {
        return Recipe::Gone(dir.to_owned());
    }
    match read.map(|manifest| manifest.agent.resume) {
        Some(crate::manifest::Resume::Anywhere) => Recipe::Anywhere,
        Some(crate::manifest::Resume::Here) => Recipe::Here,
        // A record older than sources: judged by its workspace.
        None if record.source.is_none() => Recipe::Here,
        None => Recipe::Unread,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence<'a> {
    /// Pid running in it now.
    pub running: Option<u32>,
    /// Where it last ran.
    pub workspace: &'a str,
    pub any_workspace_exists: bool,
    pub recipe: Recipe,
}

/// `None`: the box has no record. Left alone: nothing can tell which workspace it served.
pub fn home_verdict(evidence: Option<Evidence<'_>>) -> Verdict {
    let Some(evidence) = evidence else {
        return Verdict::Unproven(
            "this home records no workspace, so nothing can tell whether it is still wanted"
                .to_owned(),
        );
    };
    if let Some(pid) = evidence.running {
        return Verdict::Live(format!("pid {pid} is running in it"));
    }
    let workspace = evidence.workspace;
    match evidence.recipe {
        Recipe::Gone(role) => Verdict::Dead(format!(
            "the role at {role} no longer exists, so nothing can start this box"
        )),
        Recipe::Anywhere => Verdict::Live("its role lets any workspace resume it".to_owned()),
        _ if evidence.any_workspace_exists => Verdict::Live(format!(
            "a workspace it ran in is still there; last {workspace}"
        )),
        Recipe::Unread => Verdict::Unproven(format!(
            "{workspace} and every other workspace it ran in are gone, and its role \
             could not be read to say whether another may resume it"
        )),
        Recipe::Here => Verdict::Dead(format!(
            "{workspace} no longer exists, nor any other workspace it ran in"
        )),
    }
}

/// The report prints this and the caller deletes from it, so what is
/// described is what is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan<'a> {
    pub take: Vec<&'a Item>,
    pub keep: Vec<&'a Item>,
    /// Bytes `--unreferenced` would add. Zero when this sweep already takes them.
    pub offered: u64,
}

pub fn plan(items: &[Item], sweep: Sweep) -> Plan<'_> {
    let (take, keep) = items.iter().partition(|item| item.verdict.taken_by(sweep));
    let offered = if sweep.unreferenced {
        0
    } else {
        items
            .iter()
            .filter(|item| matches!(item.verdict, Verdict::Unreferenced(_)))
            .map(|item| item.bytes)
            .sum()
    };
    Plan {
        take,
        keep,
        offered,
    }
}

/// `(taken, kept)` in bytes.
#[must_use]
pub fn weights(plan: &Plan<'_>) -> (u64, u64) {
    let weight = |of: &[&Item]| -> u64 { of.iter().map(|item| item.bytes).sum() };
    (weight(&plan.take), weight(&plan.keep))
}

/// The total under every listing of the store.
#[must_use]
pub fn totals(plan: &Plan<'_>) -> String {
    let (taken, kept) = weights(plan);
    format!("{} reclaimable, {} kept", Bytes(taken), Bytes(kept))
}

pub fn report(items: &[Item], sweep: Sweep, plan: &Plan<'_>) -> String {
    if items.is_empty() {
        return format!("{EMPTY}\n");
    }
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(items.len() * 2);
    for item in items {
        rows.push(item.cells());
        // The reason on its own row, so a long sentence never widens the size column.
        rows.push(vec![
            String::new(),
            String::new(),
            item.verdict.reason().to_owned(),
        ]);
    }
    let mut text = crate::table::render(&rows);
    text.push_str(&format!("\n{}\n", totals(plan)));
    if !sweep.delete && !plan.take.is_empty() {
        text.push_str("nothing was removed; run `wormhole gc --delete` to give it back\n");
    }
    if plan.offered > 0 {
        text.push_str(&format!(
            "{} more is referenced by no box here; \
             `wormhole gc --delete --unreferenced` gives that back too\n",
            Bytes(plan.offered)
        ));
    }
    text
}

pub struct Bytes(pub u64);

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0;
        for (limit, suffix, scale) in [
            (1024u64.pow(3), "GB", 1024u64.pow(3)),
            (1024u64.pow(2), "MB", 1024u64.pow(2)),
            (1024, "kB", 1024),
        ] {
            if bytes >= limit {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "one decimal place of a size a person reads"
                )]
                return write!(f, "{:.1} {suffix}", bytes as f64 / scale as f64);
            }
        }
        write!(f, "{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare `--delete`, and one widened by `--unreferenced`.
    const LOOK: Sweep = Sweep {
        delete: true,
        unreferenced: false,
    };
    const WIDE: Sweep = Sweep {
        delete: true,
        unreferenced: true,
    };

    fn taken(verdict: &Verdict, sweep: Sweep) -> bool {
        let items = [item("/d/x", 1, verdict.clone())];
        !plan(&items, sweep).take.is_empty()
    }

    fn said(items: &[Item], sweep: Sweep) -> String {
        report(items, sweep, &plan(items, sweep))
    }

    fn kept(any_workspace_exists: bool, recipe: Recipe) -> Option<Evidence<'static>> {
        Some(Evidence {
            running: None,
            workspace: "/home/me/proj",
            any_workspace_exists,
            recipe,
        })
    }

    #[test]
    fn a_home_whose_workspace_is_gone_is_dead() {
        let verdict = home_verdict(kept(false, Recipe::Here));
        assert!(taken(&verdict, LOOK), "{verdict:?}");
        assert!(verdict.reason().contains("/home/me/proj"));
    }

    #[test]
    fn a_home_whose_workspace_is_still_there_is_live() {
        for recipe in [Recipe::Here, Recipe::Unread] {
            assert!(!taken(&home_verdict(kept(true, recipe)), WIDE));
        }
    }

    #[test]
    fn a_box_any_workspace_may_resume_is_live_without_its_workspaces() {
        let verdict = home_verdict(kept(false, Recipe::Anywhere));
        assert!(!taken(&verdict, WIDE), "{verdict:?}");
    }

    #[test]
    fn a_box_whose_role_is_gone_is_dead_wherever_it_ran() {
        let verdict = home_verdict(kept(true, Recipe::Gone("/roles/alphaca".to_owned())));
        assert!(taken(&verdict, LOOK), "{verdict:?}");
        assert!(verdict.reason().contains("/roles/alphaca"), "{verdict:?}");
    }

    #[test]
    fn a_box_recipe_is_read_for_who_may_still_start_it() {
        let made_here = crate::home::Record {
            key: "w-0123456789ab".to_owned(),
            id: "0123456789ab".to_owned(),
            workspace: PathBuf::from("/w"),
            earlier: Vec::new(),
            role: None,
            source: None,
            alias: None,
            name: None,
            agent: None,
            created_unix: 1,
            started_unix: 1,
        };
        let anywhere = crate::manifest::parse(&format!(
            "version = 1\n[agent]\nresume = \"anywhere\"\n\
             [image]\nbase = \"x\"\nbase_sha256 = \"{}\"\n",
            "a".repeat(64)
        ))
        .expect("valid");
        let all = |_: &Path| true;
        assert_eq!(recipe(&made_here, None, all), Recipe::Here);
        let role = crate::home::Record {
            role: Some("alphaca".to_owned()),
            source: Some("dir:/roles/alphaca".to_owned()),
            ..made_here
        };
        assert_eq!(recipe(&role, Some(&anywhere), all), Recipe::Anywhere);
        assert_eq!(recipe(&role, None, all), Recipe::Unread);
        assert_eq!(
            recipe(&role, Some(&anywhere), |_| false),
            Recipe::Gone("/roles/alphaca".to_owned())
        );
        let older = crate::home::Record {
            source: None,
            ..role
        };
        assert_eq!(recipe(&older, None, all), Recipe::Here);
    }

    #[test]
    fn a_box_whose_role_cannot_be_read_and_whose_workspaces_are_gone_is_unproven() {
        let verdict = home_verdict(kept(false, Recipe::Unread));
        assert!(matches!(verdict, Verdict::Unproven(_)), "{verdict:?}");
    }

    #[test]
    fn a_lock_outlives_its_box_and_then_becomes_reclaimable() {
        let kept = keys(&["proj-0123456789ab"]);
        assert!(taken(&lock_verdict("gone-0123456789ab", &kept), LOOK));
        assert!(!taken(&lock_verdict("proj-0123456789ab", &kept), WIDE));
    }

    #[test]
    fn a_record_whose_home_is_gone_is_dead() {
        let kept = keys(&["proj-0123456789ab"]);
        assert!(taken(&kept_verdict("gone-0123456789ab", &kept), LOOK));
        assert!(!taken(&kept_verdict("proj-0123456789ab", &kept), WIDE));
    }

    fn keys(names: &[&str]) -> std::collections::BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_build_claim_is_never_judged_as_a_box_that_is_gone() {
        let build = format!("build-{}", "ab".repeat(32));
        assert!(!taken(&lock_verdict(&build, &keys(&[])), WIDE));
        // A workspace called `build` is still a box, judged by its home.
        assert!(taken(&lock_verdict("build-0123456789ab", &keys(&[])), LOOK));
    }

    #[test]
    fn the_plan_is_what_the_report_describes_and_what_the_caller_removes() {
        let items = [
            item("/d/dead", 1, Verdict::Dead("gone".to_owned())),
            item("/d/unref", 2, Verdict::Unreferenced("nothing".to_owned())),
            item("/d/live", 4, Verdict::Live("in use".to_owned())),
        ];
        let narrow = plan(&items, LOOK);
        assert_eq!(narrow.take.len(), 1);
        assert_eq!(narrow.take[0].path, PathBuf::from("/d/dead"));
        assert_eq!(narrow.offered, 2);

        let wide = plan(&items, WIDE);
        assert_eq!(wide.take.len(), 2);
        assert_eq!(wide.keep.len(), 1);
        // Already taking it, so there is nothing left to offer.
        assert_eq!(wide.offered, 0);
    }

    fn referenced(digests: &[&str]) -> std::collections::BTreeSet<String> {
        digests.iter().map(|d| (*d).to_owned()).collect()
    }

    #[test]
    fn a_built_thing_no_box_starts_from_is_unreferenced() {
        let verdict = built_verdict("def", &referenced(&["abc"]), true, "image");
        assert!(matches!(verdict, Verdict::Unreferenced(_)), "{verdict:?}");
        assert!(verdict.reason().contains("image"), "{verdict:?}");
    }

    #[test]
    fn unreferenced_is_given_back_only_when_it_is_asked_for_by_name() {
        let verdict = built_verdict("def", &referenced(&["abc"]), true, "image");
        assert!(!taken(&verdict, LOOK), "{verdict:?}");
        assert!(taken(&verdict, WIDE), "{verdict:?}");
    }

    #[test]
    fn a_built_thing_a_box_starts_from_is_live_however_it_is_asked() {
        let verdict = built_verdict("abc", &referenced(&["abc"]), true, "image");
        assert!(matches!(verdict, Verdict::Live(_)), "{verdict:?}");
        assert!(!taken(&verdict, WIDE), "{verdict:?}");
    }

    #[test]
    fn nothing_is_unreferenced_while_a_recipe_could_not_be_read() {
        let verdict = built_verdict("abc", &referenced(&[]), false, "base");
        assert!(matches!(verdict, Verdict::Unproven(_)), "{verdict:?}");
        assert!(!taken(&verdict, WIDE), "{verdict:?}");
    }

    #[test]
    fn a_home_that_records_no_workspace_is_never_removed_on_a_guess() {
        let verdict = home_verdict(None);
        assert!(!taken(&verdict, WIDE), "{verdict:?}");
        assert!(matches!(verdict, Verdict::Unproven(_)));
    }

    fn item(path: &str, bytes: u64, verdict: Verdict) -> Item {
        Item {
            path: PathBuf::from(path),
            bytes,
            verdict,
            guard: None,
        }
    }

    #[test]
    fn a_home_with_a_process_in_it_is_live_whatever_else_is_gone() {
        let verdict = home_verdict(Some(Evidence {
            running: Some(42),
            workspace: "/home/me/proj",
            any_workspace_exists: false,
            recipe: Recipe::Gone("/roles/x".to_owned()),
        }));
        assert_eq!(verdict, Verdict::Live("pid 42 is running in it".to_owned()));
    }

    #[test]
    fn a_checkout_lives_as_long_as_a_role_is_pinned_to_it() {
        let pinned = std::collections::BTreeSet::from(["abc".to_owned()]);
        assert!(matches!(
            checkout_verdict("abc", &pinned, true),
            Verdict::Live(_)
        ));
        let stale = checkout_verdict("def", &pinned, true);
        assert!(!taken(&stale, LOOK), "{stale:?}");
        assert!(taken(&stale, WIDE), "{stale:?}");
        let unsure = checkout_verdict("def", &pinned, false);
        assert!(!taken(&unsure, WIDE), "{unsure:?}");
    }

    #[test]
    fn a_half_built_tree_is_live_while_built_and_dead_after() {
        assert!(!taken(&partial_verdict(true, "image"), WIDE));
        assert!(taken(&partial_verdict(false, "image"), LOOK));
    }

    #[test]
    fn the_report_totals_what_would_come_back_and_what_stays() {
        let items = [
            item(
                "/d/homes/gone-abc",
                2 * 1024 * 1024 * 1024,
                Verdict::Dead("/w/gone no longer exists".to_owned()),
            ),
            item(
                "/d/images/abc",
                1024 * 1024 * 1024,
                Verdict::Unproven("nothing records what uses this".to_owned()),
            ),
        ];
        let text = said(&items, Sweep::default());
        assert!(text.contains("2.0 GB reclaimable"), "{text}");
        assert!(text.contains("1.0 GB kept"), "{text}");
        assert!(text.contains("/d/homes/gone-abc"), "{text}");
        assert!(text.contains("no longer exists"), "{text}");
        assert!(text.contains("gc --delete"), "{text}");
    }

    #[test]
    fn the_report_does_not_offer_the_delete_hint_when_it_is_deleting() {
        let items = [item("/d/x", 1, Verdict::Dead("gone".to_owned()))];
        assert!(!said(&items, LOOK).contains("gc --delete"));
    }

    #[test]
    fn the_report_says_how_much_more_the_unreferenced_flag_would_give_back() {
        let items = [item(
            "/d/images/abc",
            1024 * 1024 * 1024,
            Verdict::Unreferenced("no box on this host starts from this image".to_owned()),
        )];
        let offered = said(&items, LOOK);
        assert!(offered.contains("1.0 GB more"), "{offered}");
        assert!(offered.contains("--unreferenced"), "{offered}");
        // Already taking it: there is nothing left to offer.
        let widened = said(&items, WIDE);
        assert!(!widened.contains("--unreferenced"), "{widened}");
        assert!(widened.contains("1.0 GB reclaimable"), "{widened}");
    }

    #[test]
    fn an_empty_data_home_says_so() {
        assert!(said(&[], Sweep::default()).contains("nothing in the data home"));
    }

    #[test]
    fn sizes_read_as_a_person_reads_them() {
        assert_eq!(Bytes(512).to_string(), "512 B");
        assert_eq!(Bytes(2048).to_string(), "2.0 kB");
        assert_eq!(Bytes(1024 * 1024 * 3 / 2).to_string(), "1.5 MB");
    }
}
