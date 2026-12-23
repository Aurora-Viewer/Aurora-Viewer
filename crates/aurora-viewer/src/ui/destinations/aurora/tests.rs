use super::*;
use crate::demo::destinations::{Fixture, history};
use crate::destination_guide::Source;

const ADULT: AgentAccess = AgentAccess { max: 42, preferred: 42 };
const GENERAL: AgentAccess = AgentAccess { max: 13, preferred: 13 };

/// The demo's guide, read as the window reads it.
fn demo_guide(access: AgentAccess) -> DestinationGuide {
    let ctx = egui::Context::default();
    let mut g = DestinationGuide::default();
    for _ in 0..3 {
        g.poll(&ctx, None, Some(Source::Demo(Fixture::Full)), access, true, Instant::now());
    }
    assert_eq!(g.load, Load::Ready);
    g
}

fn key(g: &DestinationGuide, category: &str, ratings: [bool; 3], access: AgentAccess) -> Key {
    Key {
        generation: g.generation,
        category: g.categories.iter().position(|c| c.key == category).expect("a demo category"),
        ratings: effective(ratings, access),
        sort: Sort::Population,
        hide_visited: false,
        visited: (0, 0),
        language: "en",
    }
}

fn names(g: &DestinationGuide, cache: &Cache) -> Vec<String> {
    cache.items.iter().map(|i| g.categories[i.cat].places[i.idx].name.clone()).collect()
}

#[test]
fn whats_hot_lists_by_population_within_the_ratings() {
    let g = demo_guide(ADULT);
    let none = HashSet::new();
    let cache = build(&g.categories, key(&g, guide::HOT, [true, true, false], ADULT), "", &none);
    let listed = names(&g, &cache);
    assert_eq!(listed.len(), 7);
    assert_eq!(listed[0], "Blue Neon Club", "the most people first");
    let pops: Vec<u32> = cache.items.iter().map(|i| g.categories[i.cat].places[i.idx].population).collect();
    assert!(pops.windows(2).all(|w| w[0] >= w[1]));
    // a place of What's Hot Now is shown under its own category
    let clubs = g.categories.iter().position(|c| c.key == "clubs").unwrap();
    assert_eq!(cache.items[0].home, clubs);
    let expected = aurora_i18n::tr!("destinations-count", category = aurora_i18n::tr!("destinations-hot"), count = 7i64);
    assert_eq!(cache.count_line, expected);
    // General only
    let cache = build(&g.categories, key(&g, guide::HOT, [true, false, false], ADULT), "", &none);
    assert_eq!(cache.items.len(), 4);
    assert!(cache.items.iter().all(|i| g.categories[i.cat].places[i.idx].rating == 13));
}

#[test]
fn a_rating_above_the_account_never_counts() {
    assert_eq!(effective([true, true, true], GENERAL), [true, false, false]);
    assert_eq!(effective([true, true, true], ADULT), [true, true, true]);
    let mature = AgentAccess { max: 21, preferred: 21 };
    assert_eq!(effective([true, true, true], mature), [true, true, false]);
    // the demo's adult club stays out of a General account's list, even
    // with every toggle on
    let g = demo_guide(ADULT);
    let none = HashSet::new();
    let cache = build(&g.categories, key(&g, "clubs", [true, true, true], GENERAL), "", &none);
    assert!(cache.items.is_empty(), "{:?}", names(&g, &cache));
    let cache = build(&g.categories, key(&g, "clubs", [true, true, true], ADULT), "", &none);
    assert_eq!(names(&g, &cache), ["Blue Neon Club", "Velvet Lounge"]);
}

#[test]
fn the_search_covers_the_whole_guide_once() {
    let g = demo_guide(ADULT);
    let none = HashSet::new();
    let cache = build(&g.categories, key(&g, "games", [true, true, false], ADULT), "  SAIKO ", &none);
    // Saiko Gardens is in two categories, Garden Concert's region matches
    let mut listed = names(&g, &cache);
    listed.sort();
    assert_eq!(listed, ["Garden Concert", "Saiko Gardens"]);
    let expected = aurora_i18n::tr!(
        "destinations-count",
        category = aurora_i18n::tr!("destinations-results"),
        count = 2i64
    );
    assert_eq!(cache.count_line, expected);
}

#[test]
fn visited_places_are_marked_and_can_be_hidden() {
    let regions = visited_regions(&history());
    assert!(regions.contains("lantern isle") && regions.contains("pixelreach"), "{regions:?}");
    let g = demo_guide(ADULT);
    let mut k = key(&g, guide::HOT, [true, true, false], ADULT);
    let cache = build(&g.categories, k, "", &regions);
    let visited: Vec<String> = cache
        .items
        .iter()
        .filter(|i| i.visited)
        .map(|i| g.categories[i.cat].places[i.idx].name.clone())
        .collect();
    assert_eq!(visited, ["Lantern Isle", "Pixel Arcade"]);
    assert!(cache.items.iter().filter(|i| i.visited).all(|i| i.third.is_some()));
    k.hide_visited = true;
    let cache = build(&g.categories, k, "", &regions);
    assert_eq!(cache.items.len(), 5);
    assert!(cache.items.iter().all(|i| !i.visited));
}

#[test]
fn the_orders_and_an_event_end() {
    let g = demo_guide(ADULT);
    let none = HashSet::new();
    let mut k = key(&g, guide::HOT, [true, true, false], ADULT);
    k.sort = Sort::Name;
    let cache = build(&g.categories, k, "", &none);
    let listed = names(&g, &cache);
    let mut sorted = listed.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    assert_eq!(listed, sorted);
    k.sort = Sort::Newest;
    let cache = build(&g.categories, k, "", &none);
    let dates: Vec<&str> = cache
        .items
        .iter()
        .map(|i| g.categories[i.cat].places[i.idx].published.as_str())
        .collect();
    assert!(dates.windows(2).all(|w| w[0] >= w[1]), "{dates:?}");
    // the demo's concert ends in a few days: its date shows
    let events = build(&g.categories, key(&g, "events", [true, true, false], ADULT), "", &none);
    let (_, m, d) = g.categories.iter().find(|c| c.key == "events").unwrap().places[0]
        .until
        .expect("the concert ends");
    let expected = aurora_i18n::tr!("destinations-until", date = crate::ui::land::day_month(None, m as usize, d as i64));
    assert_eq!(events.items[0].until.as_deref(), Some(expected.as_str()));
    assert!(events.items[0].location.starts_with("Saikomori · "));
}

#[test]
fn a_teleport_goes_the_way_of_the_guides_links() {
    let g = demo_guide(ADULT);
    let place = &g.categories.iter().find(|c| c.key == "nature").unwrap().places[0];
    let ctx = egui::Context::default();
    teleport(&ctx, place);
    show_on_map(&ctx, place);
    about_land(&ctx, place);
    let asked = crate::ui::context::take_requests(&ctx);
    assert!(
        matches!(&asked[..], [
            CtxAction::TeleportToPlace(r1, p1),
            CtxAction::ShowPlace(r2, _),
            CtxAction::ShowPlaceInfo(r3, _),
        ] if r1 == &place.region && r2 == &place.region && r3 == &place.region && p1.distance(place.pos.round()) < 0.01),
        "{asked:?}"
    );
}

#[test]
fn a_landmark_waits_for_the_places_region() {
    let g = demo_guide(ADULT);
    let place = &g.categories.iter().find(|c| c.key == "nature").unwrap().places[0];
    let history = history();
    let env = |here| Env {
        history: &history,
        access: ADULT,
        here,
        map: None,
        me: None,
    };
    let upper = place.region.to_uppercase();
    assert!(here(&env(Some(&upper)), place));
    assert!(!here(&env(Some("Elsewhere")), place));
    assert!(!here(&env(None), place));
}

#[test]
fn the_planet_shows_the_list_it_was_asked_for() {
    let g = demo_guide(ADULT);
    let mut visited = HashSet::new();
    let mut state = AuroraState::default();
    let key = key(&g, "nature", [true, true, false], ADULT);
    let cache = build(&g.categories, key, "", &visited);
    let listed = |list: Vec<&Place>| list.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    // "Show on Earth": the category's places, in its order
    state.planet_list = true;
    assert_eq!(listed(state.planet_places(&g.categories, &cache)), names(&g, &cache));
    // the Planet entry: every place of the guide once, within the ratings
    state.planet_list = false;
    let all = state.planet_places(&g.categories, &cache);
    let slugs: HashSet<&str> = all.iter().map(|p| p.slug.as_str()).collect();
    assert_eq!(slugs.len(), all.len(), "each place once");
    assert!(all.len() > cache.items.len());
    assert!(all.iter().all(|p| p.rating < 42));
    // the toolbar's filters: visited places and the crowd
    let first = all[0].region.to_lowercase();
    visited.insert(first.clone());
    state.visited.1 = visited.clone();
    let mut hidden = key;
    hidden.hide_visited = true;
    let cache = build(&g.categories, hidden, "", &visited);
    let rest = state.planet_places(&g.categories, &cache);
    assert!(!rest.is_empty() && rest.iter().all(|p| p.region.to_lowercase() != first));
    state.people = People::Busy;
    assert!(state.planet_places(&g.categories, &cache).iter().all(|p| p.population >= BUSY));
    // a search: its results, however the planet was opened
    let cache = build(&g.categories, key, "lantern", &visited);
    assert!(!cache.items.is_empty());
    assert_eq!(listed(state.planet_places(&g.categories, &cache)), names(&g, &cache));
}

/// The window's body inside Search, its field's text beside it.
struct Bench {
    ctx: egui::Context,
    p: Palette,
    state: AuroraState,
    guide: DestinationGuide,
    map: crate::world::worldmap::WorldMap,
    text: String,
    action: Option<Action>,
    size: Vec2,
    time: f64,
}

impl Bench {
    fn new(size: Vec2) -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        let mut bench = Self {
            ctx,
            p: theme.palette(),
            state: AuroraState::default(),
            guide: demo_guide(ADULT),
            map: Default::default(),
            text: String::new(),
            action: None,
            size,
            time: 0.0,
        };
        bench.frame(Vec::new());
        bench
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 0.1;
        let rect = Rect::from_min_size(Pos2::ZERO, self.size);
        let env = Env {
            history: &[],
            access: ADULT,
            here: None,
            map: Some(&self.map),
            me: None,
        };
        let (state, guide, text, p) = (&mut self.state, &mut self.guide, &mut self.text, &self.p);
        let mut action = None;
        let out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                let mut body = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                action = state.embedded(&mut body, p, guide, &env, text);
            },
        );
        self.action = action.or(self.action);
        crate::ui::login::test_output(out)
    }

    /// Clicks the first text `label` drawn, then draws the result.
    fn click(&mut self, label: &str) {
        fn rect(shape: &egui::Shape, label: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(Rect::from_min_size(t.pos, t.galley.size())),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| rect(s, label)),
                _ => None,
            }
        }
        let out = self.frame(Vec::new());
        let pos = out
            .shapes
            .iter()
            .find_map(|s| rect(&s.shape, label))
            .unwrap_or_else(|| panic!("no {label:?} on screen"))
            .center();
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                },
            ]);
        }
        self.frame(Vec::new());
    }

    fn know(&mut self, region: &str, at: (u32, u32)) {
        self.map.sims.insert(
            at,
            crate::world::worldmap::SimInfo {
                name: region.to_owned(),
                access: 13,
                flags: 0,
                image: uuid::Uuid::nil(),
                size_x: 256,
                size_y: 256,
            },
        );
    }

    fn cache(&self) -> &Cache {
        self.state.cache.as_ref().expect("a list")
    }

    fn listed(&self) -> Vec<String> {
        names(&self.guide, self.cache())
    }

    /// The label and the places of a category, busiest first.
    fn category(&self, key: &str) -> (String, HashSet<String>) {
        let c = self.guide.categories.iter().find(|c| c.key == key).expect("a demo category");
        let places = c.places.iter().filter(|p| p.rating < 42);
        (c.name.clone(), places.map(|p| p.name.clone()).collect())
    }

    /// The places marked on the world map.
    fn marked(&self) -> Option<Vec<String>> {
        crate::place_search::map_marks(&self.ctx).map(|marks| marks.iter().map(|m| m.name.clone()).collect())
    }
}

/// The widened window's rail, then the compact one's chips.
const SIZES: [Vec2; 2] = [Vec2::new(1100.0, 640.0), Vec2::new(640.0, 640.0)];

#[test]
fn a_category_and_the_whole_planet_leave_the_search() {
    for size in SIZES {
        let mut b = Bench::new(size);
        let (editors, places) = b.category("editor");
        let search = |b: &mut Bench| {
            b.text = "neonvale".into();
            b.frame(Vec::new());
            assert!(b.listed().contains(&"Blue Neon Club".to_owned()), "{:?}", b.listed());
        };
        // a category: its places, and the Search window's field emptied
        search(&mut b);
        b.click(&editors);
        assert_eq!(b.text, "", "{size:?}");
        assert!(b.state.page == Page::Guide);
        assert_eq!(b.listed().into_iter().collect::<HashSet<_>>(), places, "{size:?}");
        // every place, on the planet
        search(&mut b);
        b.click(aurora_i18n::tr!("planet-all"));
        assert_eq!(b.text, "", "{size:?}");
        assert!(b.state.page == Page::Planet && !b.state.planet_lists(b.cache()));
        assert_eq!(b.state.planet_places(&b.guide.categories, b.cache()).len(), b.cache().total);
        // the field typed in again: its results
        search(&mut b);
        assert!(b.state.page == Page::Guide);
    }
}

#[test]
fn details_on_the_planet_search_the_place_by_its_name() {
    let mut b = Bench::new(SIZES[0]);
    b.click(aurora_i18n::tr!("planet-all"));
    b.click(aurora_i18n::tr!("planet-details"));
    assert!(b.state.page == Page::Guide);
    assert_eq!(b.text, "Blue Neon Club", "the busiest place, picked by itself");
    assert_eq!(b.listed()[0], b.text);
    let picked = b.guide.categories.iter().flat_map(|c| &c.places).find(|p| p.name == b.text);
    assert_eq!(b.state.selected, picked.map(|p| p.slug.clone()));
}

#[test]
fn show_on_map_marks_the_list_until_the_map_closes() {
    let show = aurora_i18n::tr!("common-show-on-map");
    for size in SIZES {
        let mut b = Bench::new(size);
        let (editors, _) = b.category("editor");
        b.click(&editors);
        let regions: Vec<(String, String)> = b
            .cache()
            .items
            .iter()
            .map(|i| &b.guide.categories[i.cat].places[i.idx])
            .map(|p| (p.name.clone(), p.region.clone()))
            .collect();
        // no region known: the first place, looked up as from its own button
        let _ = crate::ui::context::take_requests(&b.ctx);
        b.click(show);
        assert_eq!(b.action, Some(Action::WorldMap));
        assert_eq!(b.marked(), Some(Vec::new()));
        let asked = crate::ui::context::take_requests(&b.ctx);
        assert!(
            matches!(&asked[..], [CtxAction::ShowPlace(r, _)] if *r == regions[0].1),
            "{asked:?}"
        );
        // its region answers: the mark comes by itself
        b.know(&regions[0].1, (1000, 1000));
        b.frame(Vec::new());
        assert_eq!(b.marked(), Some(vec![regions[0].0.clone()]));
        // asked again with regions known: the map shows them together, and
        // nothing is looked up
        b.know(&regions[1].1.to_uppercase(), (1200, 900));
        b.click(show);
        assert_eq!(b.marked().map(|m| m.len()), Some(2));
        assert!(crate::place_search::take_map_fit(&b.ctx));
        assert!(crate::ui::context::take_requests(&b.ctx).is_empty());
        // another list: its own places
        b.text = regions[1].0.clone();
        b.frame(Vec::new());
        assert!(b.marked().is_some_and(|m| m.contains(&regions[1].0) && !m.contains(&regions[0].0)));
        // the map closed: nothing marks it again
        crate::place_search::clear_map_marks(&b.ctx);
        b.text.clear();
        b.frame(Vec::new());
        b.frame(Vec::new());
        assert_eq!(b.marked(), None);
    }
}

#[test]
fn the_list_buttons_keep_their_icons_where_their_names_do_not_fit() {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }
    let show = aurora_i18n::tr!("destinations-show-on-earth");
    for (width, named) in [(640.0, true), (MIN_SIZE.x, false)] {
        let mut b = Bench::new(Vec2::new(width, 640.0));
        let mut drawn = Vec::new();
        for s in &b.frame(Vec::new()).shapes {
            texts(&s.shape, &mut drawn);
        }
        assert_eq!(drawn.iter().any(|t| t == show), named, "{width}: {drawn:?}");
        assert!(drawn.contains(&b.cache().count_line), "{width}: the count is whole");
    }
}
