use super::*;
use crate::demo::destinations::{Fixture, history};
use crate::destination_guide::Source;
use crate::place_search::regions::today;
use std::time::Duration;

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
            CtxAction::ShowPlaceOnLegacyMap(r2, _),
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

/// The window's body inside Search, its field's text beside it, and what
/// the app does after it.
struct Bench {
    ctx: egui::Context,
    p: Palette,
    state: AuroraState,
    guide: DestinationGuide,
    map: crate::world::worldmap::WorldMap,
    tiles: crate::ui::map_tiles::MapTiles,
    text: String,
    action: Option<Action>,
    size: Vec2,
    start: Instant,
    time: f64,
    /// The grid, whose regions are kept on the PC if `keep`.
    grid: &'static str,
    keep: bool,
    /// The world map is drawn; the agent is in a region, and where on the
    /// grid.
    map_drawn: bool,
    in_region: bool,
    me: Option<(f64, f64)>,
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
            tiles: crate::ui::map_tiles::MapTiles::new(),
            text: String::new(),
            action: None,
            size,
            start: Instant::now(),
            time: 0.0,
            grid: "test",
            keep: false,
            map_drawn: false,
            in_region: true,
            me: None,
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
            me: self.me,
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
        self.serve();
        crate::ui::login::test_output(out)
    }

    /// What the app does each frame, the window drawn or not.
    fn serve(&mut self) {
        let frame = lookup::Frame {
            grid: self.grid,
            keep: self.keep,
            map_drawn: self.map_drawn,
            in_region: self.in_region,
            me: self.me,
            access: ADULT,
            map_allowed: true,
            bodies: Default::default(),
            moon: None,
            now: self.start + Duration::from_secs_f64(self.time),
        };
        self.state.serve(&self.ctx, &mut self.map, &mut self.tiles, &self.guide, &frame);
    }

    /// Half a second, the window drawn: what the map learnt is taken in.
    fn wait(&mut self) {
        for _ in 0..5 {
            self.frame(Vec::new());
        }
    }

    /// The regions looked up over `frames` frames, a tenth of a second each,
    /// and when.
    fn looked_up(&mut self, frames: usize) -> Vec<(f64, String)> {
        let _ = self.map.take_commands();
        let mut asked = Vec::new();
        for _ in 0..frames {
            self.frame(Vec::new());
            for command in self.map.take_commands() {
                if let aurora_net::NetCommand::MapNameRequest { name } = command {
                    asked.push((self.time, name));
                }
            }
        }
        asked
    }

    /// The regions of these places, the busiest place's first, each once.
    fn regions(&self, places: impl Fn(&Place) -> bool) -> Vec<String> {
        let mut places: Vec<&Place> = self.guide.categories.iter().flat_map(|c| &c.places).filter(|p| places(p)).collect();
        places.sort_by(|a, b| b.population.cmp(&a.population).then_with(|| region_key(a).cmp(&region_key(b))));
        let mut seen = HashSet::new();
        places.into_iter().map(region_key).filter(|r| seen.insert(r.clone())).collect()
    }

    /// The texts drawn and where, those outside their list left out.
    fn texts(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        self.texts_seen(events).into_iter().map(|(text, rect, _)| (text, rect)).collect()
    }

    /// `texts`, each with the area that shows it.
    fn texts_seen(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect, Rect)> {
        fn add(shape: &egui::Shape, seen: Rect, out: &mut Vec<(String, Rect, Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    let rect = t.galley.rect.translate(t.pos.to_vec2());
                    if seen.contains(rect.center()) {
                        out.push((t.galley.text().to_owned(), rect, seen));
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| add(s, seen, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in &self.frame(events).shapes {
            add(&s.shape, s.clip_rect, &mut out);
        }
        out
    }

    /// What the text search holds: a place of each name, from this source.
    fn find(&self, places: &[(crate::place_search::Source, &str)]) {
        use crate::place_search::{Candidate, Index, Target};
        let candidate = |(n, &(source, name)): (usize, &(crate::place_search::Source, &str))| {
            Candidate::new(source, name, name, Target::Landmark(uuid::Uuid::from_u128(n as u128)))
        };
        let candidates = places.iter().enumerate().map(candidate).collect();
        crate::place_search::publish(&self.ctx, std::sync::Arc::new(Index::new(candidates, 1)));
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
        crate::place_search::map_marks(&self.ctx).map(|marks| marks.places.iter().map(|m| m.name.clone()).collect())
    }

    /// More of them are still being looked up.
    fn coming(&self) -> bool {
        crate::place_search::map_marks(&self.ctx).is_some_and(|marks| marks.coming)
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

/// Search's Discover button on a text just typed: the planet at the first
/// click, with that search's places.
#[test]
fn the_planet_opens_on_the_text_just_typed() {
    let mut b = Bench::new(SIZES[0]);
    b.state.selected = Some("kept".into());
    b.state.planet_on(&b.text);
    b.frame(Vec::new());
    assert!(b.state.page == Page::Planet && !b.state.planet_lists(b.cache()));
    assert_eq!(b.state.selected.as_deref(), Some("kept"), "the same text changes nothing");
    b.state.page = Page::Guide;
    b.text = " neonvale ".into();
    b.state.planet_on(&b.text);
    for _ in 0..2 {
        b.frame(Vec::new());
        assert!(b.state.page == Page::Planet && b.state.planet_lists(b.cache()));
        assert!(b.listed().contains(&"Blue Neon Club".to_owned()), "{:?}", b.listed());
    }
}

/// The nearest first: listed again once the agent is elsewhere, not at each
/// of its steps, nor for another order.
#[test]
fn the_nearest_places_first_follow_the_agent() {
    let mut b = Bench::new(SIZES[0]);
    let (editors, _) = b.category("editor");
    b.click(&editors);
    let regions: Vec<String> = b
        .cache()
        .items
        .iter()
        .map(|i| b.guide.categories[i.cat].places[i.idx].region.clone())
        .collect();
    let (first, last) = (&regions[0], &regions[regions.len() - 1]);
    assert_ne!(first, last);
    b.know(first, (1000, 1000));
    b.know(last, (1300, 1000));
    b.wait();
    let nearest = |b: &Bench| {
        let item = &b.cache().items[0];
        b.guide.categories[item.cat].places[item.idx].region.clone()
    };
    let go = |b: &mut Bench, x: f64| {
        b.me = Some((x, 1000.5));
        b.frame(Vec::new());
    };
    b.state.sort = Sort::Distance;
    go(&mut b, 1290.1);
    assert_eq!(nearest(&b), *last);
    go(&mut b, 1010.1);
    assert_eq!(nearest(&b), *first);
    // a few metres on: the same list, and in another order anywhere
    let made = |b: &mut Bench| std::mem::replace(&mut b.state.cache.as_mut().expect("a list").count_line, "old".into()) != "old";
    assert!(made(&mut b));
    go(&mut b, 1010.12);
    assert!(!made(&mut b));
    go(&mut b, 1010.9);
    assert!(made(&mut b));
    b.state.sort = Sort::Name;
    b.frame(Vec::new());
    assert!(made(&mut b));
    go(&mut b, 1290.1);
    assert!(!made(&mut b));
    // a region learnt while the list shows changes the nearest first alone
    b.know("Somewhere", (1100, 1000));
    b.wait();
    assert!(!made(&mut b));
    b.state.sort = Sort::Distance;
    b.frame(Vec::new());
    assert!(made(&mut b));
    b.know("Elsewhere", (1200, 1000));
    b.wait();
    assert!(made(&mut b));
}

/// The best match's buttons keep clear of its name however narrow the
/// window is, and its card holds its lines however large the text is.
#[test]
fn the_best_match_keeps_its_buttons_beside_its_name() {
    use crate::place_search::Source;
    /// The boxes and the texts drawn.
    fn drawn(shape: &egui::Shape, boxes: &mut Vec<Rect>, texts: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| drawn(s, boxes, texts)),
            egui::Shape::Rect(r) => boxes.push(r.rect),
            egui::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => {}
        }
    }
    let high = |r: &Rect, height: f32| (r.height() - height).abs() < 0.5;
    let mut labelled = Vec::new();
    let (short, long) = ("Neonvale", "Neonvale Harbour of the Northern Lights");
    for (name, scale) in [(short, 1.0), (long, 1.0), (short, 1.6)] {
        for width in [MIN_SIZE.x, 420.0, 640.0, WIDE, 880.0, 913.0, 1000.0, 1280.0] {
            let mut b = Bench::new(Vec2::new(width, 640.0));
            crate::theme::Theme::default().apply(&b.ctx, scale);
            b.find(&[(Source::Region, name)]);
            b.text = name.to_owned();
            b.frame(Vec::new());
            let (mut boxes, mut texts) = (Vec::new(), Vec::new());
            for s in &b.frame(Vec::new()).shapes {
                drawn(&s.shape, &mut boxes, &mut texts);
            }
            // (the order of a search is called "Best match" too)
            let heading = aurora_i18n::tr!("place-search-best-match");
            let headings = texts.iter().filter(|(t, _)| t == heading).map(|(_, r)| *r);
            let (heading, card) = headings
                .flat_map(|h| boxes.iter().map(move |r| (h, *r)))
                .find(|(h, r)| (64.0..120.0).contains(&r.height()) && r.contains(h.center()))
                .unwrap_or_else(|| panic!("no best match at {width}: {texts:?} {boxes:?}"));
            assert_eq!(high(&card, 64.0), scale == 1.0, "{scale}: {card:?}");
            let lines = texts
                .iter()
                .filter(|(_, r)| (r.left() - heading.left()).abs() < 1.0 && r.top() >= heading.top());
            let mut lines: Vec<Rect> = lines.map(|(_, r)| *r).filter(|r| r.top() < card.bottom()).collect();
            lines.sort_by(|a, b| a.top().total_cmp(&b.top()));
            assert!(lines.iter().all(|r| card.contains_rect(*r)), "{scale}: {lines:?} in {card:?}");
            texts.retain(|(_, r)| card.contains(r.center()));
            boxes.retain(|r| high(r, 32.0) && card.contains_rect(*r));
            let left = boxes.iter().map(|r| r.left()).fold(f32::INFINITY, f32::min);
            assert!(boxes.len() >= 2 && left > heading.left(), "{width}: {boxes:?} in {card:?}");
            for (text, r) in &texts {
                assert!(
                    r.right() <= left || r.left() > left,
                    "{width}: {text:?} at {r:?}, the buttons from {left}"
                );
                assert!(r.right() <= card.right(), "{width}: {text:?} at {r:?} in {card:?}");
            }
            labelled.push(texts.iter().any(|(t, _)| t == aurora_i18n::tr!("common-legacy-map")));
        }
    }
    assert!(
        labelled[7] && !labelled[8],
        "names where they fit, icons where they do not: {labelled:?}"
    );
}

/// Another region in the square of one of the list's: the old one is let go,
/// though the map knows as many regions. A reply that says the same again
/// changes nothing.
#[test]
fn a_square_that_changes_its_region_moves_the_places() {
    let mut b = Bench::new(SIZES[0]);
    let regions = b.regions(|p| p.rating < 42);
    b.know(&regions[0], (1000, 1000));
    b.wait();
    assert_eq!(b.state.squares.by_name.get(&regions[0]), Some(&(1000, 1000)));
    let revision = b.state.squares.revision;
    b.know(&regions[0], (1000, 1000));
    b.wait();
    assert_eq!(b.state.squares.revision, revision);
    b.know(&regions[1], (1000, 1000));
    b.wait();
    assert_eq!(b.state.squares.by_name.get(&regions[0]), None);
    assert_eq!(b.state.squares.by_name.get(&regions[1]), Some(&(1000, 1000)));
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
    let show = aurora_i18n::tr!("common-legacy-map");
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
        // no region known yet: the map opens for the whole list, never for
        // one of its places
        let _ = crate::ui::context::take_requests(&b.ctx);
        b.click(show);
        assert_eq!(b.action, Some(Action::LegacyMap));
        assert_eq!(b.marked(), Some(Vec::new()));
        assert!(b.coming() && crate::place_search::take_map_fit(&b.ctx));
        assert!(crate::ui::context::take_requests(&b.ctx).is_empty());
        // a region answers: the mark comes by itself, the window drawn or not
        b.know(&regions[0].1, (1000, 1000));
        b.wait();
        assert_eq!(b.marked(), Some(vec![regions[0].0.clone()]));
        b.know(&regions[1].1.to_uppercase(), (1200, 900));
        b.map_drawn = true;
        b.time += 1.0;
        b.serve();
        assert_eq!(b.marked().map(|m| m.len()), Some(2));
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

/// Where RLVa refuses a teleport to a place (@tploc), the Teleport buttons
/// are greyed: a click asks nothing.
#[test]
fn a_teleport_refused_by_rlva_is_greyed() {
    use crate::ui::place_search::{Gate, publish_gate};
    let label = aurora_i18n::tr!("common-teleport-3");
    // (a tall narrow window: the picked place is under the globe)
    let tall = Vec2::new(COMPACT_SIZE.x, 1000.0);
    for (size, planet) in [(SIZES[0], false), (SIZES[1], false), (SIZES[0], true), (tall, true)] {
        let mut b = Bench::new(size);
        if planet {
            b.click(aurora_i18n::tr!("planet-all"));
        } else {
            let item = &b.cache().items[0];
            b.state.opened = Some(b.guide.categories[item.cat].places[item.idx].slug.clone());
        }
        for location in [true, false, true] {
            publish_gate(&b.ctx, Gate { location, landmark: true });
            let _ = crate::ui::context::take_requests(&b.ctx);
            b.click(label);
            let asked = crate::ui::context::take_requests(&b.ctx).len();
            assert_eq!(asked, usize::from(location), "{size:?}, the planet: {planet}");
        }
    }
}

/// The places found above the guide's: as many as the view has room for,
/// also when the window is widened or narrowed on the same text.
#[test]
fn the_places_found_follow_the_width_of_the_window() {
    use crate::place_search::Source;
    let mut b = Bench::new(SIZES[0]);
    let visits = ["Lantern Quay", "Lantern Mill", "Lantern Gate"];
    b.find(&visits.map(|name| (Source::Recent, name)));
    b.text = "lantern".into();
    for (size, rows) in [(SIZES[0], 2), (SIZES[1], 3), (SIZES[0], 2)] {
        b.size = size;
        b.frame(Vec::new());
        let texts = b.texts(Vec::new());
        assert_eq!(
            visits.iter().filter(|v| texts.iter().any(|(t, _)| t == *v)).count(),
            rows,
            "{size:?}: {texts:?}"
        );
    }
}

/// In a low window the places found leave no room under them: the guide's
/// cards are reached by scrolling, at their whole height.
#[test]
fn the_cards_scroll_with_the_places_found_above_them() {
    use crate::place_search::Source;
    let mut b = Bench::new(Vec2::new(1100.0, 340.0));
    let found = [
        (Source::Recent, "Lantern Quay"),
        (Source::Recent, "Lantern Mill"),
        (Source::Saved, "Lantern Gate"),
        (Source::Saved, "Lantern Farm"),
        (Source::Region, "Lantern Bay"),
        (Source::Region, "Lantern Hill"),
        (Source::Region, "Lantern Wood"),
    ];
    b.find(&found);
    b.text = "lantern".into();
    b.frame(Vec::new());
    let item = &b.cache().items[0];
    let category = b.cache().labels[item.home].clone();
    // the card's second line, in the column between the rail and the preview
    let card = |texts: &[(String, Rect)]| {
        let column = RAIL_W..1100.0 - PANEL_W;
        texts.iter().any(|(t, r)| *t == category && column.contains(&r.left()))
    };
    let texts = b.texts(Vec::new());
    assert!(texts.iter().any(|(t, _)| t == found[0].1), "{texts:?}");
    assert!(!card(&texts), "{texts:?}");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -600.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Default::default(),
    };
    b.frame(vec![egui::Event::PointerMoved(Pos2::new(480.0, 200.0))]);
    b.frame(vec![wheel]);
    b.wait();
    let texts = b.texts(Vec::new());
    assert!(card(&texts), "{texts:?}");
}

/// A larger text and a narrow window: no text runs into another one nor out
/// of the window or the card it is on, in the toolbar, on the cards, over the
/// globe, in its legend, on the picked place's card with the list under it
/// and in its preview. The filters' names go first, and the preview's buttons
/// one under the other.
#[test]
fn a_larger_text_keeps_the_texts_apart() {
    let wide = [WIDE, 1000.0, WIDE_SIZE.x, 1400.0];
    let every = [MIN_SIZE.x, COMPACT_SIZE.x, 640.0].into_iter().chain(wide);
    // the cards, the whole guide on the planet, a category's places there
    let mut cases = wide.map(|width| ("cards", width)).to_vec();
    cases.extend(every.clone().map(|width| ("planet", width)));
    cases.extend(every.map(|width| ("category", width)));
    // (the space above and below a line's letters may be shared)
    let letters = |r: &Rect| r.shrink2(Vec2::new(1.0, r.height() * 0.12));
    let mut clashes = Vec::new();
    for (page, width) in cases {
        let planet = page != "cards";
        for scale in [1.0, 1.3, 1.6, 2.0] {
            let mut b = Bench::new(Vec2::new(width, 700.0));
            crate::theme::Theme::default().apply(&b.ctx, scale);
            match page {
                "planet" => b.state.show_planet(),
                "category" => b.state.show_on_earth(),
                _ => {}
            }
            b.wait();
            assert_eq!(b.state.page == Page::Planet, planet);
            let texts = b.texts_seen(Vec::new());
            let case = format!("{page}, {width} wide, text {scale}");
            for (i, (text, rect, seen)) in texts.iter().enumerate() {
                // (the chips' row scrolls sideways)
                let chip = width < WIDE && rect.top() < 40.0;
                if !chip && (rect.left() < seen.left() - 0.5 || rect.right() > seen.right() + 0.5) {
                    clashes.push(format!("{case}: {text:?} {rect:?} runs out of {seen:?}"));
                }
                for (other, at, _) in &texts[i + 1..] {
                    if letters(rect).intersect(letters(at)).is_positive() && text != other {
                        clashes.push(format!("{case}: {text:?} {rect:?} over {other:?} {at:?}"));
                    }
                }
            }
            let named = |name| texts.iter().any(|(t, ..)| t == name);
            // the legend, whole or not at all: the narrow window has no room
            // for it
            for name in [
                aurora_i18n::tr!("planet-activity"),
                aurora_i18n::tr!("planet-lower"),
                aurora_i18n::tr!("planet-higher"),
            ] {
                assert_eq!(named(name), planet && width >= WIDE, "{case}: {name}, {texts:?}");
            }
            // with the normal text, the filters keep their names in the
            // windows' own sizes
            if scale == 1.0 && width >= COMPACT_SIZE.x {
                let (people, sort) = (People::Any.label(), Sort::Relevance.label());
                let ratings = width < WIDE || named(aurora_i18n::tr!("common-moderate"));
                assert!(named(people) && named(sort) && ratings, "{case}: {texts:?}");
                assert!(named(aurora_i18n::tr!("destinations-maturity")), "{case}: {texts:?}");
                // and the preview, drawn last, its buttons in pairs
                let line = |name| texts.iter().rfind(|(t, ..)| t == name).map(|(_, r, _)| r.top());
                let (map, earth) = (
                    line(aurora_i18n::tr!("common-legacy-map")),
                    line(aurora_i18n::tr!("destinations-show-on-earth")),
                );
                assert!(planet || (map.is_some() && map == earth), "{case}: {texts:?}");
            }
        }
    }
    assert!(clashes.is_empty(), "{}", clashes.join("\n"));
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

#[test]
fn the_places_shown_are_looked_up_a_few_a_second_the_busiest_first() {
    let mut b = Bench::new(SIZES[0]);
    // the guide's list alone asks nothing, nor anything on the way elsewhere
    assert!(b.looked_up(20).is_empty());
    b.in_region = false;
    b.click(aurora_i18n::tr!("planet-all"));
    assert!(b.looked_up(20).is_empty());
    b.in_region = true;
    // the map has the busiest one already; a place rated Adult is not shown
    let regions = b.regions(|p| p.rating < 42);
    let adult = b.regions(|p| p.rating == 42);
    assert!(adult.iter().any(|r| !regions.contains(r)));
    b.know(&regions[0].to_uppercase(), (1000, 1000));
    let asked = b.looked_up(60);
    let names: Vec<&str> = asked.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, regions[1..].iter().collect::<Vec<_>>());
    for (i, (from, _)) in asked.iter().enumerate() {
        let second = asked[i..].iter().filter(|(at, _)| at - from < 1.0).count();
        assert!(second <= 4, "{asked:?}");
    }
    // each once: the grid did not answer, nothing asks again
    assert!(b.looked_up(20).is_empty());
}

#[test]
fn a_closed_planet_looks_nothing_up() {
    let mut b = Bench::new(SIZES[0]);
    b.click(aurora_i18n::tr!("planet-all"));
    assert!(!b.looked_up(5).is_empty());
    // the app goes on, the window closed or minimized (the frame it was last
    // drawn in is over)
    for _ in 0..20 {
        b.time += 0.1;
        b.serve();
    }
    assert!(b.map.take_commands().is_empty());
    assert!(!b.looked_up(5).is_empty(), "drawn again, it goes on");
}

/// The regions kept on the PC are read off the frame: none of the places
/// shown is looked up before, the file may have it.
#[test]
fn nothing_is_looked_up_while_the_regions_kept_are_read() {
    const GRID: &str = "lookup-test";
    let folder = crate::settings::cache_dir().join("planet");
    let files = [folder.join("lookup-test-regions.txt"), folder.join("lookup-test.bin")];
    let settled = || assert!(files.iter().all(|f| crate::saves::wait_for(f, crate::saves::BEFORE_READ)));
    let mut b = Bench::new(SIZES[0]);
    let regions = b.regions(|p| p.rating < 42);
    let mut earlier = KeptRegions::default();
    crate::place_search::until(|| earlier.open(GRID, today()));
    earlier.learn(&regions[0], (1000, 1000), today());
    earlier.save_now(Instant::now());
    settled();
    // the disk is slow
    let (release, held) = crossbeam_channel::bounded::<()>(0);
    crate::saves::in_turn(files[0].clone(), move || {
        let _ = held.recv();
    });
    (b.grid, b.keep) = (GRID, true);
    b.click(aurora_i18n::tr!("planet-all"));
    assert!(b.looked_up(20).is_empty());
    assert!(b.state.squares.by_name.is_empty());
    drop(release);
    settled();
    let asked: Vec<String> = b.looked_up(60).into_iter().map(|(_, name)| name).collect();
    assert_eq!(asked, regions[1..]);
    assert_eq!(b.state.squares.by_name[&regions[0]], (1000, 1000));
    settled();
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn a_list_on_the_map_is_looked_up_while_the_map_is_drawn() {
    let mut b = Bench::new(SIZES[0]);
    let (editors, places) = b.category("editor");
    b.click(&editors);
    b.click(aurora_i18n::tr!("common-legacy-map"));
    assert!(b.looked_up(10).is_empty(), "the map is not open yet");
    b.map_drawn = true;
    let first = b.looked_up(3);
    assert_eq!(first.len(), 1);
    // minimized: it waits, and goes on where it stopped
    b.map_drawn = false;
    assert!(b.looked_up(10).is_empty());
    b.map_drawn = true;
    let asked: Vec<String> = first.into_iter().chain(b.looked_up(12)).map(|(_, name)| name).collect();
    let regions = b.regions(|p| places.contains(&p.name));
    assert_eq!(asked, regions);
    // the answers may still come, and all but the last one do: that one is
    // waited for a little longer
    assert!(b.coming());
    for (i, region) in regions[..regions.len() - 1].iter().enumerate() {
        b.know(region, (1000 + i as u32, 1000));
    }
    b.looked_up(3);
    assert!(b.coming());
    b.looked_up(20);
    assert!(!b.coming());
    // asked for again: nothing is still to come
    b.click(aurora_i18n::tr!("common-legacy-map"));
    assert!(!b.coming() && b.marked().is_some_and(|m| m.len() == places.len() - 1));
    // the map closed
    crate::place_search::clear_map_marks(&b.ctx);
    b.click(&b.category("nature").0);
    assert!(b.looked_up(10).is_empty());
}

#[test]
fn a_region_found_earlier_is_shown_at_once_and_let_go_when_the_grid_says_so() {
    let mut b = Bench::new(SIZES[0]);
    let regions = b.regions(|p| p.rating < 42);
    let old = today() - 40;
    for (i, region) in regions.iter().enumerate() {
        let day = if i < 3 { old } else { today() };
        b.state.regions.learn(region, (900 + i as u32, 1000), day);
    }
    // (as if read from the file)
    b.state.regions.revision += 1;
    b.click(aurora_i18n::tr!("planet-all"));
    let shown = |b: &Bench, region: &str| b.state.squares.by_name.get(region).copied();
    assert!(
        regions
            .iter()
            .enumerate()
            .all(|(i, r)| shown(&b, r) == Some((900 + i as u32, 1000)))
    );
    // only those last seen over a month ago are looked up again
    let asked: Vec<String> = b.looked_up(30).into_iter().map(|(_, name)| name).collect();
    assert_eq!(asked, regions[..3]);
    // one answers from elsewhere, one is gone, another region is in the
    // third one's square
    b.know(&regions[0], (1500, 1200));
    b.map.names_not_found.insert(regions[1].clone(), Instant::now());
    b.know("Newcomer", (902, 1000));
    b.wait();
    assert_eq!(shown(&b, &regions[0]), Some((1500, 1200)));
    assert_eq!((shown(&b, &regions[1]), shown(&b, &regions[2])), (None, None));
    assert_eq!(b.state.regions.squares().count(), regions.len() - 2);
    assert!(b.state.regions.fresh(&regions[0], today()));
}

/// The guide is read again with the window minimized: the list on the map is
/// the old guide's, whose places are not where it says any more.
#[test]
fn a_guide_read_again_waits_for_its_list() {
    let mut b = Bench::new(SIZES[0]);
    let (editors, _) = b.category("editor");
    b.click(&editors);
    let region = b.regions(|p| p.rating < 42)[0].clone();
    b.click(aurora_i18n::tr!("common-legacy-map"));
    b.map_drawn = true;
    let marked = b.marked();
    b.guide.categories.truncate(1);
    b.guide.categories[0].places.truncate(1);
    b.guide.generation += 1;
    b.know(&region, (1000, 1000));
    b.time += 1.0;
    b.serve();
    assert_eq!(b.marked(), marked);
    b.frame(Vec::new());
    b.serve();
    assert_ne!(b.marked(), None);
}
