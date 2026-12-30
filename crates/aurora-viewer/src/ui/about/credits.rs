// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/llfloaterabout.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/viewer_manifest.py
//     Copyright (C) 2006-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/skins/default/xui/en/floater_about.xml,
//   xui/fr/floater_about.xml, xui/ja/floater_about.xml, and
//   doc/contributions.txt at the root of the sources
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/skins/default/xui/en/floater_about.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/skins/default/xui/en/floater_about.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Credits tab of Help › About Aurora Viewer: who makes Aurora, who wrote
//! the code it follows, and the Second Life viewer's open source contributors.
//!
//! The Second Life viewer's Credits tab (`LLFloaterAbout::postBuild`) shows
//! the names that `viewer_manifest.py`'s `extract_names` takes from
//! `doc/contributions.txt` at build time, shuffled because "it's not fair to
//! always put the same people at the head of the list". Alchemy puts its own
//! team above that list; Firestorm adds its team, its contributors, its
//! support team and its translators in a tab of their own. Aurora follows
//! Alchemy's order, in three cards:
//! - its team by role ([`TEAM`], written by hand, each person once, under
//!   their main role and the name they chose; never a real name), with a
//!   link to every contributor on GitHub;
//! - the authors of the code it follows ([`AUTHORS`]: every person and body
//!   that NOTICE.md's "Authors of the ported code" credits, in alphabetical
//!   order; the tests keep the two in step), with a link to the website's
//!   Attributions page, which says who wrote what;
//! - the Second Life viewer's contributors, read from a copy of its
//!   `doc/contributions.txt` (`assets/credits/`), shuffled once a launch.

use crate::theme::Palette;
use crate::ui::sheet;
use egui::RichText;
use std::sync::OnceLock;

/// The Aurora Viewer team by role (its message key), shown in the order
/// written here: the founders in the order they chose, the others in
/// alphabetical order. Each person once, under their main role and the name
/// they chose to be shown (a resident name or a GitHub name; never a real
/// name).
pub const TEAM: &[(&str, &[&str])] = &[
    ("about-credits-founders", &["Odessa-Draekavik", "Gaalrauch"]),
    ("about-credits-project-management", &["iGao"]),
    (
        "about-credits-development",
        &["circuskid", "KanikaBreed", "Marakiinfinity", "Memekiller", "PumpkinSpicePanda"],
    ),
    ("about-credits-infrastructure-management", &["KuraiKitsune"]),
    (
        "about-credits-quality-assurance",
        &["AlcuinaMommy", "Kittychii", "monstrausmorbid", "vexxbyte", "VRVirtuosos"],
    ),
    ("about-credits-community-management", &["Mariflua"]),
    ("about-credits-community-mediation", &["Kaynaah"]),
];

/// The people and bodies who wrote or changed the code Aurora follows, as
/// NOTICE.md's "Authors of the ported code" names them. The Second Life
/// viewer, Firestorm and Alchemy themselves are named by the card's intro,
/// and a second name of someone listed ([`OTHER_NAMES`]) is left out.
pub const AUTHORS: &[&str] = &[
    "Advanced Micro Devices",
    "Aimee Walton",
    "Alexie Birman",
    "AmyLynnLaville",
    "Angeldark Raymaker",
    "Ansariel Hiller",
    "Arcane Portal",
    "Armin Weatherwax",
    "Arrehn Oberlander",
    "Ayane Lyla",
    "Beq Janus",
    "Belen Masia",
    "Chalice Yao",
    "Chanayane",
    "Chaser Zaks",
    "Christopher Colosi",
    "Cinder Biscuits",
    "Cinder Roxley",
    "Cron Stardust",
    "Dan Threebeards",
    "Darl",
    "David Neubelt",
    "Diego Gutierrez",
    "Discrete Dreamscape",
    "Drake Arconis",
    "Fernando Navarro",
    "Gaia Clary",
    "Greatfox Snowpaw",
    "HadetTheUndying",
    "Hecklezz",
    "Henri Beauchamp",
    "Holger Dammertz",
    "Holy Gavenkrantz",
    "Ima Mechanique",
    "Inigo Quilez",
    "JogiTE Clip",
    "Jonathan Yap",
    "Jorge Jimenez",
    "Jose I. Echevarria",
    "Kadah Coba",
    "Katharine Berry",
    "Kitty Barnett",
    "Latif Khalifa",
    "Liny Odell",
    "Liru Færs",
    "LordGregGreg Back",
    "Maestro Linden",
    "Manami Hokkigai",
    "Matthew Beardmore",
    "McCabe Maxsted",
    "Michal Drobot",
    "minerjr",
    "Mister Acacia",
    "MJP",
    "Modular Systems",
    "Morten S. Mikkelsen",
    "nhede Core",
    "Nicky Dasmijn",
    "NiranV Dean",
    "nya",
    "Oren Hurvitz",
    "PanteraPolnocy",
    "paperwork",
    "Patrick Sapinski",
    "Peyton Menges",
    "PyKat Resident",
    "Qarl Fizz",
    "Rebecca Ashbourne",
    "Revolution Smythe",
    "Richard Nelson",
    "Robin Cornelius",
    "Rye",
    "Sascha Willems",
    "Satomi Ahn",
    "Scratchapixel",
    "Sébastien Lagarde",
    "Sei Lisa",
    "Selo Jacobus",
    "Shyotl Kuhr",
    "Sione Lomu",
    "Stephen Hill",
    "Tankmaster Finesmith",
    "Techwolf Lupindo",
    "Testicular Slingshot",
    "The Khronos Group",
    "The mikktspace Library Developers",
    "Tinker",
    "Tonya Souther",
    "Tozh Taurog",
    "Trish",
    "Ubit Umarov",
    "Vaalith Jinn",
    "Whirly Fizzle",
    "William Weaver",
    "WoLf Loonie",
    "WolfGang Senizen",
    "Wolfspirit Magic",
    "Xenhat Liamano",
    "Zanibar",
    "Zi Ree",
    "Zwagoth Klaar",
];

/// Names NOTICE.md's "Authors of the ported code" gives that are not in
/// [`AUTHORS`]: the projects the card's intro names, and a second name of a
/// person listed under the other. Only the tests read it, to keep the card in
/// step with NOTICE.md.
#[cfg(test)]
const OTHER_NAMES: &[&str] = &[
    // the card's intro names the viewers they make
    "The Phoenix Firestorm Project",
    "Firestorm Viewer Project",
    "Alchemy Viewer Project",
    // listed as LordGregGreg Back and Armin Weatherwax
    "Greg Hendrickson",
    "arminweatherwax",
];

/// The Second Life viewer's `doc/contributions.txt`, as it ships it.
const SECONDLIFE_CONTRIBUTIONS: &str = include_str!("../../../assets/credits/secondlife-contributions.txt");

/// The every-contributor page of the repository.
const GITHUB_CONTRIBUTORS: &str = "https://github.com/Aurora-Viewer/Aurora-Viewer/graphs/contributors";
/// The website's Attributions page: who wrote what, and under which licence.
const ATTRIBUTIONS: &str = "https://auroraviewer.com/attributions/";

/// The names of a `doc/contributions.txt`, as `extract_names` reads them: its
/// header runs to the first blank line; after it, a line that starts with a
/// non-space character is a name, an indented one an issue they worked on.
pub fn contribution_names(text: &str) -> Vec<&str> {
    text.lines()
        .skip_while(|line| !line.trim().is_empty())
        .filter(|line| line.starts_with(|c: char| !c.is_whitespace()))
        .map(str::trim_end)
        .collect()
}

/// `names` in an order drawn from `seed` (Fisher–Yates on SplitMix64): the
/// same seed gives the same order.
pub fn shuffled(mut names: Vec<&str>, mut seed: u64) -> Vec<&str> {
    for i in (1..names.len()).rev() {
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        names.swap(i, (z % (i as u64 + 1)) as usize);
    }
    names
}

/// `names` in alphabetical order whatever their case.
fn alphabetical(names: &[&'static str]) -> Vec<&'static str> {
    let mut names = names.to_vec();
    names.sort_by_cached_key(|name| name.to_lowercase());
    names
}

/// The lists as they are shown, built once.
struct Lists {
    /// Each role's message key and its names.
    team: Vec<(&'static str, String)>,
    authors: String,
    /// In this launch's order.
    secondlife: String,
}

fn lists() -> &'static Lists {
    static LISTS: OnceLock<Lists> = OnceLock::new();
    LISTS.get_or_init(|| {
        use std::hash::BuildHasher;
        let seed = std::collections::hash_map::RandomState::new().hash_one(0u8);
        Lists {
            team: TEAM.iter().map(|(role, names)| (*role, names.join(", "))).collect(),
            authors: alphabetical(AUTHORS).join(", "),
            secondlife: shuffled(contribution_names(SECONDLIFE_CONTRIBUTIONS), seed).join(", "),
        }
    })
}

/// The Credits tab: a card per list, its intro, then the names as wrapped
/// paragraphs (the reference viewers' read-only text box), the team's under
/// their roles.
pub fn show(ui: &mut egui::Ui, p: &Palette, to_end: bool) {
    let lists = lists();
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("about_credits")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            card(
                ui,
                p,
                ("users-group", aurora_i18n::tr!("about-credits-team")),
                aurora_i18n::tr!("about-credits-team-intro"),
                Some((aurora_i18n::tr!("about-credits-every-contributor"), GITHUB_CONTRIBUTORS)),
                |c| {
                    for (i, (role, names)) in lists.team.iter().enumerate() {
                        if i > 0 {
                            c.add_space(7.0);
                        }
                        c.add(egui::Label::new(sheet::semibold(c, aurora_i18n::text(role), 11.5, p.violet_light)).wrap());
                        c.add_space(2.0);
                        names_label(c, p, names);
                    }
                },
            );
            card(
                ui,
                p,
                ("code", aurora_i18n::tr!("about-credits-authors")),
                aurora_i18n::tr!("about-credits-authors-intro"),
                Some((aurora_i18n::tr!("about-credits-who-wrote-what"), ATTRIBUTIONS)),
                |c| names_label(c, p, &lists.authors),
            );
            card(
                ui,
                p,
                ("world-filled", aurora_i18n::tr!("about-credits-secondlife")),
                aurora_i18n::tr!("about-credits-secondlife-intro"),
                None,
                |c| names_label(c, p, &lists.secondlife),
            );
            if to_end {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
}

/// A card: its icon and title (with a link at its right end, opened in the
/// browser), its intro, then `body`.
fn card(
    ui: &mut egui::Ui,
    p: &Palette,
    (icon, title): (&str, &str),
    intro: &str,
    link: Option<(&str, &str)>,
    body: impl FnOnce(&mut egui::Ui),
) {
    let mut card = sheet::card_begin(ui);
    let c = &mut card.child;
    let clicked = sheet::card_title(c, p, icon, title, link.map(|(text, _)| text));
    if let (Some(resp), Some((_, url))) = (clicked, link)
        && resp.on_hover_text(url).clicked()
    {
        c.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
    c.add_space(4.0);
    c.add(egui::Label::new(RichText::new(intro).size(12.0).color(p.muted)).wrap());
    c.add_space(6.0);
    body(c);
    sheet::card_end(ui, p, card);
}

/// Names joined by commas, folded to the card's width.
fn names_label(ui: &mut egui::Ui, p: &Palette, names: &str) {
    ui.add(egui::Label::new(RichText::new(names).size(12.0).color(p.ink)).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NOTICE.md at the repository root.
    const NOTICE: &str = include_str!("../../../../../NOTICE.md");

    /// NOTICE.md's "Authors of the ported code", up to the next heading.
    fn authors_section() -> &'static str {
        NOTICE
            .split("## Authors of the ported code")
            .nth(1)
            .and_then(|s| s.split("\n## ").next())
            .expect("NOTICE.md credits the authors of the ported code")
    }

    #[test]
    fn reads_the_names_of_a_contributions_file_as_extract_names_does() {
        let text = "Linden Lab would like to acknowledge\ncontributions from:\n\n\
                    Able Whitman\n\tVWR-650\n\tVWR-1460\nZi Ree  \n    STORM-1\n\nAimee Trescothick\n";
        assert_eq!(contribution_names(text), vec!["Able Whitman", "Zi Ree", "Aimee Trescothick"]);
    }

    #[test]
    fn the_second_life_viewers_contributors_are_all_read() {
        let names = contribution_names(SECONDLIFE_CONTRIBUTIONS);
        assert!(names.len() > 400, "only {} names read", names.len());
        assert!(names.iter().all(|n| !n.is_empty() && n.trim() == *n));
        // the header's own lines are not names
        assert!(!names.iter().any(|n| n.contains("Linden Lab would like")));
    }

    #[test]
    fn a_shuffle_keeps_every_name_and_follows_its_seed() {
        let names: Vec<&str> = AUTHORS.to_vec();
        let a = shuffled(names.clone(), 7);
        let mut sorted = a.clone();
        sorted.sort_unstable();
        let mut expected = names.clone();
        expected.sort_unstable();
        assert_eq!(sorted, expected);
        assert_eq!(a, shuffled(names.clone(), 7));
        assert_ne!(a, shuffled(names, 8));
    }

    #[test]
    fn the_authors_are_sorted_whatever_their_case() {
        let sorted = alphabetical(AUTHORS);
        assert!(sorted.windows(2).all(|w| w[0].to_lowercase() <= w[1].to_lowercase()));
        // a name in lower case is not put after every capital
        let at = |name: &str| sorted.iter().position(|n| *n == name).expect("listed");
        assert!(at("Michal Drobot") < at("minerjr") && at("minerjr") < at("Mister Acacia"));
    }

    /// Every name of the team and of the authors is shown once, and no list
    /// is empty.
    #[test]
    fn no_name_twice() {
        let team: Vec<&str> = TEAM.iter().flat_map(|(_, names)| names.iter().copied()).collect();
        for list in [&team[..], AUTHORS] {
            assert!(!list.is_empty());
            let mut seen = std::collections::HashSet::new();
            assert!(list.iter().all(|name| seen.insert(name.to_lowercase())), "{list:?}");
        }
    }

    /// Each role of the team has its people and its name in English, French
    /// and Japanese (a missing message shows its key).
    #[test]
    fn every_role_is_named_and_has_people() {
        for (role, names) in TEAM {
            assert!(!names.is_empty(), "{role}");
            for language in ["en", "fr", "ja"] {
                assert_ne!(aurora_i18n::text_in(language, role), *role, "{language}: {role}");
            }
        }
    }

    /// Each author the card names is credited by NOTICE.md: no name made up
    /// or misspelt here.
    #[test]
    fn every_author_shown_is_credited_in_notice_md() {
        let section = authors_section();
        let missing: Vec<_> = AUTHORS.iter().chain(OTHER_NAMES).filter(|name| !section.contains(*name)).collect();
        assert!(missing.is_empty(), "not in NOTICE.md's Authors of the ported code: {missing:?}");
    }

    /// Each person of NOTICE.md's "Contributors to the sources" table is
    /// shown: the name before their tags or their features.
    #[test]
    fn every_contributor_to_the_sources_is_shown() {
        let table = authors_section()
            .split("**Contributors to the sources.**")
            .nth(1)
            .expect("NOTICE.md has the contributors to the sources");
        let mut checked = 0;
        let mut missing = Vec::new();
        // the header row opens with "Original code's contributor"
        for row in table.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Original")) {
            let cell = row.split('|').nth(1).unwrap_or_default().trim();
            let name = cell.split([':', '(']).next().unwrap_or_default().trim();
            checked += 1;
            if !AUTHORS.contains(&name) {
                missing.push(name.to_owned());
            }
        }
        assert!(checked > 50, "the contributors table was not read");
        assert!(
            missing.is_empty(),
            "add them to AUTHORS (ui/about/credits.rs), or to OTHER_NAMES for a second name: {missing:?}"
        );
    }

    /// Each holder of a "Copyright © year name" of the authors' table is
    /// shown, or named by OTHER_NAMES.
    #[test]
    fn every_copyright_holder_of_the_ported_code_is_shown() {
        let table = authors_section()
            .split("**Contributors to the sources.**")
            .next()
            .unwrap_or_default();
        let mut checked = 0;
        let mut missing = Vec::new();
        for (at, mark) in table.match_indices("© ") {
            // the years, then the holder up to a comma, a semicolon, a
            // bracket, a dash or the end of the cell
            let rest = table[at + mark.len()..].trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | ',' | ' '));
            let holder = rest.split([',', ';', '(', '|', '—']).next().unwrap_or_default().trim();
            if holder.is_empty() || !holder.starts_with(|c: char| c.is_alphabetic()) {
                continue;
            }
            checked += 1;
            let shown = AUTHORS.iter().chain(OTHER_NAMES).any(|name| holder.starts_with(name));
            if !shown {
                missing.push(holder.to_owned());
            }
        }
        assert!(checked > 40, "the authors' table was not read");
        assert!(
            missing.is_empty(),
            "add them to AUTHORS (ui/about/credits.rs), or to OTHER_NAMES for a project or a second name: {missing:?}"
        );
    }
}
