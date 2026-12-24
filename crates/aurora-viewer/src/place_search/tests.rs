// Ported from MCD Next (tests/test_place_search.cpp, tests/test_destinations.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The forgiving matcher and the sources ranked together: typos, short
//! words, accents, word order, partial matches, the recent places, the
//! location field.

use super::fuzzy::{self, Kind, Query, Text};
use super::*;

fn m(query: &str, text: &str) -> Outcome {
    fuzzy::match_text(&Query::new(query), &Text::new(text))
}

fn kind_of(word: &str, text: &str) -> Kind {
    fuzzy::match_word(&fuzzy::fold(word), &Text::new(text), true).kind
}

/// The texts in the order the matcher ranks them for the query (only those
/// that match).
fn ranked<'a>(query: &str, texts: &[&'a str]) -> Vec<&'a str> {
    let mut v: Vec<(&str, Outcome)> = texts.iter().map(|t| (*t, m(query, t))).filter(|(_, r)| r.found()).collect();
    // a stable insertion sort, as the original
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && fuzzy::better(&v[j].1, &v[j - 1].1) {
            v.swap(j, j - 1);
            j -= 1;
        }
    }
    v.into_iter().map(|(t, _)| t).collect()
}

#[test]
fn fold_case_accents_and_punctuation() {
    assert_eq!(fuzzy::fold("  LONDON City "), "london city");
    assert_eq!(fuzzy::fold("Café Größe"), "cafe grosse");
    assert_eq!(fuzzy::fold("Łódź"), "lodz");
    assert_eq!(fuzzy::fold("Æon Œuvre"), "aeon oeuvre");
    assert_eq!(fuzzy::fold("Wild Pack's Halloween"), "wild packs halloween");
    assert_eq!(fuzzy::fold("Pack\u{2019}s"), "packs");
    assert_eq!(fuzzy::fold("Bay-of_Dreams/Isle"), "bay of dreams isle");
    assert_eq!(fuzzy::fold("Cafe\u{301}"), "cafe");
    assert_eq!(fuzzy::fold("ＡＢＣ"), "abc");
    assert_eq!(fuzzy::fold("Москва"), "москва");
    assert_eq!(fuzzy::fold("东京、塔"), "东京 塔");
    assert_eq!(fuzzy::fold("!!!"), "");
    assert_eq!(fuzzy::fold(""), "");
    assert_eq!(fuzzy::words("  Kona  BEACH,x "), vec!["kona", "beach", "x"]);
    assert_eq!(fuzzy::length("东京"), 2);
}

#[test]
fn distance_counts_typos_with_transpositions() {
    assert_eq!(fuzzy::distance("london", "london", 2), 0);
    assert_eq!(fuzzy::distance("londn", "london", 2), 1);
    assert_eq!(fuzzy::distance("lodnon", "london", 2), 1);
    assert_eq!(fuzzy::distance("lindon", "london", 2), 1);
    assert_eq!(fuzzy::distance("londonn", "london", 2), 1);
    assert_eq!(fuzzy::distance("lnodn", "london", 2), 2);
    assert_eq!(fuzzy::distance("paris", "london", 2), 3);
    assert_eq!(fuzzy::distance("a", "abcdef", 1), 2);
    assert_eq!(fuzzy::distance("äbc", "abc", 1), 1);
    assert_eq!(
        (
            fuzzy::allowed_typos(3),
            fuzzy::allowed_typos(4),
            fuzzy::allowed_typos(6),
            fuzzy::allowed_typos(7)
        ),
        (0, 1, 1, 2)
    );
}

#[test]
fn word_kinds_from_exact_to_letters_in_order() {
    assert_eq!(kind_of("london", "London City"), Kind::Exact);
    assert_eq!(kind_of("lon", "London City"), Kind::Prefix);
    assert_eq!(kind_of("m", "Miami Beach"), Kind::Prefix);
    assert_eq!(kind_of("i", "Miami Beach"), Kind::None);
    assert_eq!(kind_of("ami", "Miami Beach"), Kind::Infix);
    assert_eq!(kind_of("londn", "London City"), Kind::Fuzzy);
    assert_eq!(kind_of("lnod", "London City"), Kind::Fuzzy);
    assert_eq!(kind_of("lond", "Lindon"), Kind::Fuzzy);
    assert_eq!(kind_of("lnd", "London"), Kind::Subsequence);
    assert_eq!(kind_of("bod", "Bay of Dreams"), Kind::Initials);
    assert_eq!(kind_of("baydreams", "Bay Dreams"), Kind::Prefix);
    assert_eq!(kind_of("newy", "New York Harbor"), Kind::Prefix);
    assert_eq!(kind_of("xyz", "London"), Kind::None);
    assert_eq!(kind_of("128", "Region 129"), Kind::None);
    assert_eq!(kind_of("café", "Cafe Nero"), Kind::Exact);
    assert_eq!(fuzzy::match_word("londn", &Text::new("London"), false).kind, Kind::None);
}

#[test]
fn typo_cases_find_the_place() {
    assert!(m("londn", "London").full);
    assert!(m("Lodnon", "London").full);
    assert!(m("amsterdm", "Amsterdam").full);
    assert!(m("amstredam", "Amsterdam").full);
    assert!(m("amstrdm", "Amsterdam").full);
    assert!(m("bay of dreams", "Bay of Dreams").exact);
    assert!(m("bay dreams", "Bay of Dreams").full);
    assert!(m("bay of dreams", "Bay Dreams").full);
    assert!(m("dreams bay", "Bay of Dreams").full);
    assert!(!m("zzz", "London").found());
    assert!(m("mi", "Miami").full && m("m", "Miami").full);
    assert_eq!(m("", "London").score, 1);
}

#[test]
fn ranking_exact_before_prefix_before_typo() {
    let r = ranked(
        "london",
        &["Londonderry", "London City", "Lindon", "London", "Old Town London", "Blondon"],
    );
    assert!(r.len() >= 4);
    assert_eq!(r[0], "London");
    assert!(r[1] == "London City" || r[1] == "Old Town London");
    assert!(*r.last().unwrap() == "Lindon" || *r.last().unwrap() == "Blondon");
    assert_eq!(ranked("lond", &["Lindon", "Londonderry"]), vec!["Londonderry", "Lindon"]);
    let s = ranked("mi", &["Miami", "Mi", "Kingsmill", "Mint Isle", "Omicron"]);
    assert_eq!(s.len(), 3);
    assert_eq!(s[0], "Mi");
    let f = ranked("bay dreams", &["Bay of Dreams", "Dreams", "Sunset Bay"]);
    assert_eq!(f.len(), 3);
    assert_eq!(f[0], "Bay of Dreams");
    assert!(!m("bay dreams", "Dreams").full && m("bay dreams", "Dreams").found());
    assert_eq!(
        ranked("bay of dreams", &["Bay Dreams", "Bay of Dreams"]),
        vec!["Bay of Dreams", "Bay Dreams"]
    );
    assert_eq!(
        ranked("bay dreams", &["Bay of Dreams", "Bay Dreams"]),
        vec!["Bay Dreams", "Bay of Dreams"]
    );
    assert!(m("bay dreams", "Bay of Dreams").score > m("dreams bay", "Bay of Dreams").score);
}

#[test]
fn fields_with_weights() {
    let (name, region, tags) = (
        Text::new("Kona Beach and Surfing"),
        Text::new("Kona Beach"),
        Text::new("beaches surf"),
    );
    let q = Query::new("surf");
    let r = fuzzy::match_fields(
        &q,
        &[
            Field::new(&name, 100, true),
            Field::new(&region, 90, true),
            Field::new(&tags, 60, true),
        ],
    );
    assert!(r.full && r.score > 0);
    let other = Text::new("Surf Shack");
    assert!(
        fuzzy::match_fields(&q, &[Field::new(&other, 100, true)]).score
            > fuzzy::match_fields(&q, &[Field::new(&name, 0, true), Field::new(&tags, 60, true)]).score
    );
    assert!(
        fuzzy::match_fields(
            &Query::new("kona beach"),
            &[Field::new(&name, 100, true), Field::new(&region, 90, true)]
        )
        .exact
    );
}

#[test]
fn destinations_match_name_region_categories_and_text() {
    let (name, region, cats) = (
        Text::new("Kona Beach and Surfing"),
        Text::new("Kona"),
        Text::new("Beaches Water Sports"),
    );
    let text = Text::new("A quiet lagoon with waves for every board");
    let at = |q: &str| match_destination(&Query::new(q), &name, &region, &cats, &text);
    assert!(at("surfng").full, "a typo in the name");
    assert!(at("beaches").full, "a category");
    assert!(at("lagoon").full, "a word of the text");
    assert!(!at("lagon").found(), "no typo in the text");
    assert!(at("kona").score > at("lagoon").score, "the name before the text");
}

fn cand(s: Source, name: &str, region: &str, recency: Option<usize>, pop: Option<u32>) -> Candidate {
    let mut c = Candidate::new(s, name, region, Target::Region(region.to_owned()));
    c.recency = recency;
    c.population = pop;
    c.prepared()
}

fn names<'a>(r: &Results, all: &'a [Candidate]) -> Vec<&'a str> {
    r.hits.iter().map(|h| all[h.index].name.as_str()).collect()
}

#[test]
fn combined_search_sections_and_top_hit() {
    use Source::*;
    let all = vec![
        cand(Destination, "London City Shopping", "London City", None, Some(50)),
        cand(Region, "London", "London", None, None),
        cand(Recent, "My Shop", "London City", Some(0), None),
        cand(Region, "London City", "London City", None, None),
        cand(Saved, "Tea House", "Londonderry", None, None),
        cand(Region, "Paris", "Paris", None, None),
    ];
    let r = search(&all, "londn", &Limits::default());
    assert_eq!(
        names(&r, &all),
        vec!["My Shop", "Tea House", "London", "London City", "London City Shopping"]
    );
    assert_eq!(r.count(Region, &all), 2);
    assert_eq!(r.top, None, "a typo is no exact region");
    let r = search(&all, "London", &Limits::default());
    let top = &all[r.hits[r.top.expect("top")].index];
    assert_eq!((top.name.as_str(), top.source), ("London", Region));
    let r = search(&all, "london city", &Limits::default());
    let top = &all[r.hits[r.top.expect("top")].index];
    assert_eq!((top.name.as_str(), top.source), ("London City", Region));
    let one = Limits {
        region: 1,
        ..Limits::default()
    };
    assert_eq!(search(&all, "lon", &one).count(Region, &all), 1);
    let r = search(&all, "", &Limits::default());
    assert_eq!(
        names(&r, &all),
        vec!["My Shop", "Tea House"],
        "an empty text: recent and saved only"
    );
}

/// The best match is the region named like the whole text, which Enter
/// teleports to: never the one left without the little words.
#[test]
fn a_region_named_with_a_little_word_is_itself() {
    use Source::Region;
    let region = |name: &str, people: u32| cand(Region, name, name, None, Some(people));
    let all = vec![
        region("Example", 200),
        region("Example Isle", 90),
        region("Examples", 80),
        region("The Example", 0),
        region("La Plage", 0),
        region("Love", 0),
    ];
    let one = Limits {
        region: 1,
        ..Limits::default()
    };
    let top = |all: &[Candidate], text: &str| {
        let r = search(all, text, &one);
        r.top.map(|i| all[r.hits[i].index].name.clone())
    };
    // kept however few rows there are, and however busy the others
    assert_eq!(top(&all, "the example").as_deref(), Some("The Example"));
    assert_eq!(top(&all, "Example").as_deref(), Some("Example"));
    assert_eq!(top(&all, "la plage").as_deref(), Some("La Plage"));
    assert_eq!(top(&all, "love").as_deref(), Some("Love"), "a theme's name");
    // "The Example" is not known: no region is named so, the grid is asked
    assert_eq!(top(&all[..3], "The Example"), None);
    // two names that fold to one: the one typed to the letter
    let all = vec![region("Cafe", 50), region("Café", 0)];
    for (typed, name) in [("café", "Café"), ("CAFE", "Cafe")] {
        let r = search(&all, typed, &Limits::default());
        assert_eq!(r.top.map(|i| all[r.hits[i].index].name.as_str()), Some(name));
    }
    // kept however many of the others there are, and however busy
    let mut all: Vec<Candidate> = ["Café", "Càfé", "Cáfé", "Cafê"].map(|name| region(name, 90)).into();
    all.push(region("Cafe", 0));
    let r = search(&all, "cafe", &Limits::default());
    assert_eq!(r.hits.len(), Limits::default().region);
    assert_eq!(r.top.map(|i| all[r.hits[i].index].name.as_str()), Some("Cafe"));
}

#[test]
fn boosts_recent_frequent_and_busy_but_bounded() {
    use Source::*;
    let a = cand(Region, "Miami", "Miami", None, None);
    let b = cand(Region, "Miami", "Miami", None, Some(40));
    let q = Query::new("mi");
    assert!(score(&q, &b).unwrap().score > score(&q, &a).unwrap().score);
    let mut c = cand(Region, "Miami", "Miami", Some(0), Some(100_000));
    c.visits = 9;
    assert_eq!(boost(&c), MAX_BOOST);
    let prefix = cand(Region, "Londonderry", "Londonderry", None, None);
    let mut typo = cand(Region, "Lindon", "Lindon", Some(0), Some(500));
    typo.visits = 10;
    let q2 = Query::new("lond");
    assert!(score(&q2, &prefix).unwrap().score > score(&q2, &typo).unwrap().score);
    let all = vec![
        cand(Recent, "Beach Bar", "Kona", Some(5), None),
        cand(Recent, "Beach Club", "Kona", Some(0), None),
    ];
    let r = search(&all, "beach", &Limits::default());
    assert_eq!(names(&r, &all), vec!["Beach Club", "Beach Bar"]);
}

fn item(title: &str, x: f64, y: f64, date: f64) -> HistoryItem {
    HistoryItem {
        title: title.to_owned(),
        global: DVec3::new(256_000.0 + x, 256_000.0 + y, 20.0),
        date,
        slurl: String::new(),
    }
}

fn entry(region: &str, x: f32, y: f32) -> TpEntry {
    TpEntry {
        region: region.to_owned(),
        handle: aurora_net::origin_to_handle(256_000, 256_000),
        position: Vec3::new(x, y, 30.0),
        parcel: String::new(),
        at: 0,
        grid: None,
    }
}

#[test]
fn recent_places_merge_history_and_back_forward_list() {
    // oldest first, as the history is kept
    let history = vec![
        item("Club, London City", 20.0, 220.0, 50.0),
        item("Shop, london city", 110.0, 105.0, 100.0),
        item("Ahern", 128.0, 128.0, 200.0),
        item("Shop, London City", 100.0, 100.0, 300.0),
    ];
    let session = vec![
        entry("London City", 101.0, 99.0),
        entry("Morris", 10.0, 10.0),
        entry("Ahern", 130.0, 126.0),
    ];
    let r = recent_places(&history, &session, 30);
    let titles: Vec<&str> = r.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, vec!["Shop", "Ahern", "Club", "Morris"]);
    assert_eq!(r[0].time, Some(300.0));
    assert_eq!(r[3].time, None, "walked over a border: only in the session's list");
    assert_eq!((r[0].visits, r[1].visits, r[3].visits), (3, 1, 1));
    assert!(matches!(r[3].target, Target::Session { .. }));
    assert_eq!(recent_places(&history, &session, 2).len(), 2);
    // the visits of the whole history count, whatever the number shown
    assert_eq!(recent_places(&history, &session, 1)[0].visits, 3);
    // names outside ASCII are one in any case (an OpenSim grid's)
    let history = vec![item("ÎLE DE NÉRÉE", 10.0, 10.0, 1.0), item("Île de Nérée", 12.0, 9.0, 2.0)];
    let r = recent_places(&history, &[], 30);
    assert_eq!((r.len(), r[0].visits), (1, 2));
}

/// On OpenSim two grids may have a region of the same name at the same
/// square: two places, each with its own visits and its own grid to go to.
#[test]
fn a_place_of_another_grid_is_another_place() {
    let on = |grid: &str, title: &str, date: f64| HistoryItem {
        slurl: format!("hop://{grid}/Plaza/100/100/20"),
        ..item(title, 100.0, 100.0, date)
    };
    let history = vec![
        on("one.example:8002", "Plaza", 1.0),
        on("two.example:8002", "Plaza", 2.0),
        on("one.example:8002", "Plaza", 3.0),
        // the same grid, its address written another way
        on("ONE.example:8002", "Hall, Plaza", 4.0),
    ];
    let there = |grid: Option<&str>| TpEntry {
        grid: grid.map(str::to_owned),
        ..entry("Plaza", 101.0, 99.0)
    };
    let grids = |r: &[RecentPlace]| r.iter().map(|p| p.grid.clone().unwrap_or_default()).collect::<Vec<_>>();
    let r = recent_places(&history, &[], 30);
    assert_eq!(grids(&r), vec!["one.example:8002", "two.example:8002"]);
    assert_eq!((r[0].visits, r[1].visits), (3, 1));
    // the session's list: a third grid is one more place, the two others and
    // an arrival whose grid is not known yet are those of the history
    let session = vec![
        there(Some("three.example:8002")),
        there(Some("two.example:8002")),
        there(Some("one.example:8002")),
        there(None),
    ];
    let r = recent_places(&history, &session, 30);
    assert_eq!(grids(&r), vec!["one.example:8002", "two.example:8002", "three.example:8002"]);
    assert!(matches!(&r[2].target, Target::Session { grid: Some(g), .. } if g == "three.example:8002"));
}

#[test]
fn location_field_direct_or_search() {
    // what is taken as a place is read as that place
    let ahern = |x: f32, y: f32, z: f32| {
        Some(Direct::Place(Location {
            region: "Ahern".into(),
            pos: Vec3::new(x, y, z),
            grid: None,
        }))
    };
    for direct in [
        "secondlife://Ahern/128/64/30",
        "http://maps.secondlife.com/secondlife/Ahern/128/64/30",
        "https://slurl.com/secondlife/Ahern/128/64/30",
        "Ahern/128/64/30",
        "Ahern/128/64/30/",
        " Ahern (128, 64, 30) ",
        "Plaza, Ahern (128, 64, 30) - Moderate",
        "Ahern, 128, 64, 30",
        "Ahern 128 64 30",
        "Ahern, 128 64 30",
    ] {
        assert_eq!(direct_location(direct), ahern(128.0, 64.0, 30.0), "{direct}");
    }
    for direct in ["Ahern/12/34", "Ahern (12, 34)", "Ahern, 12, 34"] {
        assert_eq!(direct_location(direct), ahern(12.0, 34.0, 0.0), "{direct}");
    }
    match direct_location("Bay%20City/1/2/3") {
        Some(Direct::Place(l)) => assert_eq!(l.region, "Bay City"),
        other => panic!("{other:?}"),
    }
    // numbers alone: where the agent is
    for here in ["128, 64, 22", "<128, 64, 22>", "128,64,22"] {
        assert_eq!(direct_location(here), Some(Direct::Here(Vec3::new(128.0, 64.0, 22.0))), "{here}");
    }
    assert_eq!(direct_location("secondlife:///"), Some(Direct::Unknown));
    for name in [
        "London",
        "bay of dreams",
        "londn",
        "   ",
        "Route 66",
        "Club 24/7",
        "Shop (2)",
        "128, 64",
        "Ahern, 128",
        "/1/2/3",
        "(1, 2, 3)",
        "1 2 3",
        "Ahern nan inf 3",
    ] {
        assert!(!is_direct_location(name), "{name}");
    }
}

/// A Hypergrid address, however long, goes the way of a SLURL, where the
/// teleport asks about the worn items it leaves behind; it is no name to look
/// up on this grid. On Second Life it is a text like any other.
#[test]
fn another_grids_address_is_a_place_on_opensim() {
    let long = "hypergrid.example.org:8002:The Welcome Area";
    assert!(long.len() > MAX_REGION_NAME);
    for address in ["grid.example:8002:Sandbox", "grid.example:8002", "grid.example:Harbor Plaza", long] {
        let there = Direct::Place(Location {
            region: address.into(),
            pos: Vec3::new(128.0, 128.0, 0.0),
            grid: None,
        });
        assert_eq!(direct_location_on(true, address), Some(there), "{address}");
        assert_eq!(direct_location_on(false, address), None, "{address}");
    }
    match direct_location_on(true, "grid.example:8002:Sandbox/1/2/3") {
        Some(Direct::Place(l)) => assert_eq!((l.region.as_str(), l.pos), ("grid.example:8002:Sandbox", Vec3::new(1.0, 2.0, 3.0))),
        other => panic!("{other:?}"),
    }
    for name in ["Sandbox", "St. Harbor", "Club: Night", "12:30", "10:30 at 5:00"] {
        assert_eq!(direct_location_on(true, name), None, "{name}");
    }
}

#[test]
fn a_place_hidden_by_showloc_is_never_offered() {
    // an arrival under RLVa @showloc: the hidden label, handle 0, no position
    let hidden = TpEntry::hidden("(Hidden parcel)", 10);
    let session = vec![entry("Morris", 10.0, 10.0), hidden.clone(), hidden];
    let r = recent_places(&[], &session, 30);
    assert_eq!(r.len(), 1, "only the place that leads somewhere");
    assert_eq!(r[0].title, "Morris");
    assert!(
        r.iter().all(|p| !matches!(p.target, Target::Session { handle: 0, .. })),
        "no teleport to the grid's origin"
    );
}

fn access(max: &str, preferred: &str) -> aurora_net::search::AgentAccess {
    aurora_net::search::AgentAccess::from_login(max, preferred)
}

fn region_names(regions: Vec<(String, u8, Option<u32>)>, a: aurora_net::search::AgentAccess) -> Vec<String> {
    let all = candidates(&Sources {
        history: &[],
        session: &[],
        landmarks: &[],
        regions,
        guide: &[],
        access: a,
    });
    all.into_iter().filter(|c| c.source == Source::Region).map(|c| c.name).collect()
}

#[test]
fn regions_follow_the_ratings_the_account_may_see() {
    let regions = || {
        vec![
            ("General".to_owned(), 13, None),
            ("Moderate".to_owned(), 21, Some(4)),
            ("Adult".to_owned(), 42, Some(9)),
            ("Unknown".to_owned(), 0, None),
            ("Down".to_owned(), 254, None),
            ("Missing".to_owned(), 255, None),
        ]
    };
    let mut general = region_names(regions(), access("PG", "PG"));
    general.sort();
    assert_eq!(
        general,
        vec!["General", "Unknown"],
        "General only; unknown counts as General (isPG)"
    );
    let mut moderate = region_names(regions(), access("M", "M"));
    moderate.sort();
    assert_eq!(moderate, vec!["General", "Moderate", "Unknown"]);
    let mut adult = region_names(regions(), access("A", "A"));
    adult.sort();
    assert_eq!(
        adult,
        vec!["Adult", "General", "Moderate", "Unknown"],
        "never a region down or missing"
    );
    // an adult account that prefers General sees General only
    let mut prefers = region_names(regions(), access("A", "PG"));
    prefers.sort();
    assert_eq!(prefers, vec!["General", "Unknown"]);
}

#[test]
fn the_guide_follows_the_ratings_too() {
    let place = |slug: &str, rating: u8| crate::destination_guide::Place {
        slug: slug.to_owned(),
        name: slug.to_owned(),
        description: String::new(),
        region: slug.to_owned(),
        pos: Vec3::new(128.0, 128.0, 20.0),
        rating,
        population: 1,
        published: String::new(),
        until: None,
        card: None,
        photo: None,
    };
    let guide = vec![crate::destination_guide::Category {
        key: "all".into(),
        name: "All".into(),
        places: vec![place("g", 13), place("m", 21), place("a", 42)],
        feed: crate::destination_guide::Feed::Ready,
    }];
    let of = |a| {
        let mut v: Vec<String> = candidates(&Sources {
            history: &[],
            session: &[],
            landmarks: &[],
            regions: Vec::new(),
            guide: &guide,
            access: a,
        })
        .into_iter()
        .map(|c| c.name)
        .collect();
        v.sort();
        v
    };
    assert_eq!(of(access("PG", "PG")), vec!["g"]);
    assert_eq!(of(access("M", "M")), vec!["g", "m"]);
    assert_eq!(of(access("A", "A")), vec!["a", "g", "m"]);
    assert_eq!(of(access("A", "M")), vec!["g", "m"], "the preference counts");
}

#[test]
fn a_region_lookup_sends_what_the_world_map_sends() {
    assert_eq!(map_search_name("  Lantern Isle "), Some("lantern isle".into()));
    assert_eq!(map_search_name("ab"), Some("ab#".into()), "under three letters: '#' added");
    assert_eq!(map_search_name("x"), Some("x#".into()));
    assert_eq!(map_search_name(""), None);
    assert_eq!(map_search_name("secondlife://Ahern/128/128/20"), None, "a SLURL goes as it is");
    assert_eq!(map_search_name("Ahern/128/128/20"), None);
    assert_eq!(map_search_name(&"a".repeat(36)), None, "longer than any region name");
    assert!(could_be_region("Lantern Isle") && !could_be_region("1, 2, 3"));
}

/// `Latest::make` of these places, waited for.
fn made(latest: &mut Latest, candidates: Vec<Candidate>, regions: (u64, usize, usize), now: Instant) {
    latest.make(regions, now, move || candidates);
    until(|| latest.take());
}

/// The regions come in several a second while places are looked up: the index
/// follows them once a second, and everything else at once.
#[test]
fn the_index_follows_the_maps_answers_once_a_second() {
    let mut latest = Latest::default();
    let t0 = Instant::now();
    assert!(latest.stale(1, (0, 0, 0), t0), "never made");
    made(&mut latest, Vec::new(), (0, 0, 0), t0);
    assert_eq!(latest.index.revision, 1);
    let at = |ms| t0 + Duration::from_millis(ms);
    assert!(!latest.stale(1, (0, 0, 0), at(5000)), "nothing new");
    assert!(!latest.stale(1, (1, 1, 0), at(250)) && latest.stale(1, (1, 1, 0), at(1000)));
    assert!(latest.stale(2, (0, 0, 0), at(250)), "another source");
    made(&mut latest, Vec::new(), (1, 1, 0), at(1000));
    assert_eq!(latest.index.revision, 2);
    // after a quiet time the first answer shows at once
    assert!(latest.stale(2, (2, 2, 0), at(9000)));
    made(&mut latest, Vec::new(), (2, 2, 0), at(9000));
    assert!(!latest.stale(2, (2, 2, 0), at(9100)));
    // a change nobody searched through is made up for, though the sources
    // look the same again
    assert!(latest.stale(3, (2, 2, 0), at(9200)) && latest.stale(2, (2, 2, 0), at(9300)));
}

/// The index is made off the frame, one at a time, and goes with the session
/// it belongs to.
#[test]
fn the_index_being_made_holds_up_no_frame() {
    let place = || {
        vec![Candidate::new(
            Source::Region,
            "Neonvale",
            "Neonvale",
            Target::Region("Neonvale".into()),
        )]
    };
    let mut latest = Latest::default();
    let t0 = Instant::now();
    assert!(latest.stale(1, (0, 0, 0), t0));
    made(&mut latest, place(), (0, 0, 0), t0);
    let slow = |latest: &mut Latest| {
        let (release, held) = crossbeam_channel::bounded::<()>(0);
        latest.make((0, 0, 0), t0, move || {
            let _ = held.recv();
            Vec::new()
        });
        release
    };
    let release = slow(&mut latest);
    // a source changes meanwhile: the last places stay, and nothing else starts
    assert!(!latest.take() && !latest.stale(2, (0, 0, 0), t0));
    assert_eq!((latest.index.revision, latest.index.candidates.len()), (1, 1));
    drop(release);
    until(|| latest.take());
    assert_eq!((latest.index.revision, latest.index.candidates.len()), (2, 0));
    assert!(latest.stale(2, (0, 0, 0), t0), "that change is still to come");
    // the session ends, with an index of its places under way
    made(&mut latest, place(), (0, 0, 0), t0);
    let release = slow(&mut latest);
    latest.clear();
    drop(release);
    assert!(!latest.take() && latest.index.candidates.is_empty());
    assert!(latest.index.revision > 3, "the lists drawn from the last one are made again");
    assert!(latest.stale(2, (0, 0, 0), t0));
}

/// Only a list that shows has the index made again.
#[test]
fn the_index_is_wanted_while_a_list_reads_it() {
    let ctx = egui::Context::default();
    assert!(!take_wanted(&ctx));
    publish(&ctx, Arc::new(Index::new(Vec::new(), 3)));
    assert!(!take_wanted(&ctx), "publishing it is not reading it");
    assert_eq!(index(&ctx).revision, 3);
    assert!(take_wanted(&ctx) && !take_wanted(&ctx));
}

/// A page pasted into the field is searched by its start alone.
#[test]
fn a_text_as_long_as_a_page_is_searched_by_its_start() {
    let page = Query::smart(&"lantern isle by the sea ".repeat(5_000));
    assert!(page.words.len() <= 24 && page.alts.len() == page.words.len());
    assert_eq!(page.words[0], "lantern");
    let word = Query::new(&"a".repeat(100_000));
    assert_eq!((word.words.len(), word.words[0].len()), (1, 160));
}
