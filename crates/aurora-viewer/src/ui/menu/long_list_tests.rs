//! A [`LongList`] beside the same entries as rows of the menus.

use super::long_list::{Entry, LongList, Version, take_work};
use super::*;
use crate::ui::widgets::elide_tests::Frames;
use egui::{Event, Key};

struct Place {
    name: String,
    folders: &'static str,
    asset: uuid::Uuid,
}

/// Places in folders that come back, one of them deep enough to be cut.
fn places(count: u128) -> Vec<Place> {
    const DEEP: &str = "Travel › A folder with quite a long name › Another one as long as it is › And the last of them all, at the end";
    (0..count)
        .map(|n| Place {
            name: match n % 7 {
                3 => format!("Harbour {n} by the lighthouse, with its name much longer than any menu has the room to show at once"),
                5 => "Same Harbour".to_owned(),
                _ => format!("Harbour {n}"),
            },
            folders: ["", "Travel", DEEP, "Travel", "Été"][n as usize / 3 % 5],
            asset: uuid::Uuid::from_u128(n / 2 + 1),
        })
        .collect()
}

/// A frame's texts in sight, as painted, and the row lit.
type Seen = (Vec<(String, String, egui::Rect)>, Option<String>);

/// The places in a sub-menu of a searched menu, as a [`LongList`] or as rows,
/// over `frames` of input: what each frame showed, and the places chosen.
fn shown(places: &[Place], as_list: bool, frames: &[Vec<Event>]) -> (Vec<Seen>, Vec<usize>) {
    let p = crate::theme::Theme::default().palette();
    LIT.set(None);
    let mut run = Frames::new();
    let ctx = run.ctx.clone();
    let mut chosen = Vec::new();
    let mut open = true;
    let entry = |at: usize| {
        places.get(at).map(|place| Entry {
            label: &place.name,
            folders: place.folders,
            asset: place.asset,
        })
    };
    let list = LongList {
        id: "places",
        icon: "map",
        enabled: true,
        version: Version::of(1, places),
        entry: &entry,
    };
    let mut view = egui::Rect::NOTHING;
    let seen = frames.iter().map(|events| {
        let texts = run.run(events.clone(), |_| {
            popup_at(&ctx, Id::unique("places"), egui::pos2(300.0, 60.0), &mut open, &p, |ui| {
                fixed_width(ui, 520.0, |ui| {
                    searchable_with_prompt(ui, &p, "", true, |ui| {
                        item(ui, &p, "", "Harbour master");
                        submenu(ui, &p, "map", "Places", true, |ui| {
                            view = ui.clip_rect();
                            if as_list {
                                chosen.extend(list.show(ui, &p));
                                return;
                            }
                            for (at, place) in places.iter().enumerate() {
                                search_path(place.folders, || {
                                    let row = if place.folders.is_empty() {
                                        item(ui, &p, "map", &place.name)
                                    } else {
                                        item_detail(ui, &p, "map", &place.name, place.folders)
                                    };
                                    if row {
                                        chosen.push(at);
                                    }
                                });
                            }
                        });
                        item(ui, &p, "", "Harbour office");
                    });
                });
            });
        });
        // (a row that only touches the edge has its text beyond it)
        let texts = texts.into_iter().filter(|t| view.intersect(t.rect).is_positive());
        (texts.map(|t| (t.source, t.shown, t.rect)).collect(), lit())
    });
    let seen = seen.collect();
    (seen, chosen)
}

fn key(key: Key) -> Vec<Event> {
    vec![Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}

fn typed(query: &str) -> Vec<Vec<Event>> {
    vec![vec![], vec![], vec![Event::Text(query.to_owned())], vec![], vec![]]
}

/// The same texts at the same places and the same row lit on every frame,
/// through a search, the arrows both ways and around the ends, the wheel and
/// Enter.
#[test]
fn a_long_list_looks_and_acts_as_the_menus_own_rows() {
    let places = places(150);
    for (query, steps) in [
        ("harbour", 40),
        ("travel harbour 1", 6),
        ("same harbour", 25),
        ("ete", 3),
        ("places 14", 4),
    ] {
        let mut frames = typed(query);
        frames.extend(std::iter::repeat_n(key(Key::ArrowDown), steps));
        frames.extend(std::iter::repeat_n(vec![], 30));
        frames.extend(std::iter::repeat_n(key(Key::ArrowUp), steps + 5));
        frames.extend(std::iter::repeat_n(vec![], 30));
        frames.push(vec![Event::PointerMoved(egui::pos2(500.0, 400.0))]);
        for _ in 0..6 {
            frames.push(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 4.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        frames.extend(std::iter::repeat_n(vec![], 30));
        frames.push(key(Key::Enter));
        let (rows, row_chosen) = shown(&places, false, &frames);
        let (list, chosen) = shown(&places, true, &frames);
        for (frame, (rows, list)) in rows.iter().zip(&list).enumerate() {
            assert_eq!(rows.1, list.1, "{query}, frame {frame}: lit");
            assert_eq!(rows.0.len(), list.0.len(), "{query}, frame {frame}: {:?} {:?}", rows.0, list.0);
            for (row, listed) in rows.0.iter().zip(&list.0) {
                assert_eq!((&row.0, &row.1), (&listed.0, &listed.1), "{query}, frame {frame}");
                assert!(row.2.min.distance(listed.2.min) < 0.1, "{query}, frame {frame}: {row:?} {listed:?}");
            }
        }
        assert_eq!(row_chosen, chosen, "{query}");
        assert!(rows[4].0.len() > 1 && !chosen.is_empty(), "{query}: it finds and runs some");
    }
}

/// The heading over places deep in folders is cut at the edge of the menu, as
/// their rows are: it ran on over what stands beside the palette.
#[test]
fn a_heading_longer_than_a_menu_of_a_set_width_is_cut() {
    let places = places(20);
    for as_list in [true, false] {
        let (seen, _) = shown(&places, as_list, &typed("harbour"));
        let texts = &seen[4].0;
        let long = |text: &&(String, String, egui::Rect)| text.0.starts_with(&"Places › Travel › ".ui_upper());
        let heading = texts.iter().find(long).expect("the heading of the deep folder");
        assert!(heading.1.ends_with('…'), "{heading:?}");
        for text in texts {
            assert!(text.2.right() <= 300.0 + 520.0 + 12.0, "{text:?}");
        }
    }
}

/// Enter runs the row the arrows reached, far below those in sight.
#[test]
fn enter_runs_a_place_far_down_a_long_list() {
    let places = places(3000);
    let mut frames = typed("harbour");
    // around the top: the menu's last row, then the list's
    frames.extend([key(Key::ArrowUp), key(Key::ArrowUp), key(Key::Enter)]);
    let (_, chosen) = shown(&places, true, &frames);
    assert_eq!(chosen, [2999]);
}

/// A query that names nothing whole lights the first place it finds before a
/// switch of Rendering types above it, as it does with the menus' own rows.
#[test]
fn a_query_lights_a_place_before_a_switch_of_rendering_types() {
    let p = crate::theme::Theme::default().palette();
    let places = places(3);
    let mut run = Frames::new();
    let ctx = run.ctx.clone();
    let (mut open, mut switched, mut chosen) = (true, false, None);
    let mut frames = typed("harb");
    frames.push(key(Key::Enter));
    for events in frames {
        run.run(events, |_| {
            popup_at(&ctx, Id::unique("places"), egui::pos2(300.0, 60.0), &mut open, &p, |ui| {
                searchable_with_prompt(ui, &p, "", true, |ui| {
                    search_path(aurora_i18n::tr!("render-types-menu"), || switched |= item(ui, &p, "", "Harbours"));
                    let list = LongList {
                        id: "places",
                        icon: "map",
                        enabled: true,
                        version: Version::of(1, &places),
                        entry: &|at| {
                            places.get(at).map(|place| Entry {
                                label: &place.name,
                                folders: place.folders,
                                asset: place.asset,
                            })
                        },
                    };
                    chosen = chosen.or(list.show(ui, &p));
                });
            });
        });
    }
    assert_eq!((switched, chosen), (false, Some(0)));
}

/// 3,000 landmarks were compared with the search and laid out on every frame:
/// 65 ms for the first letter, 12 for each frame after it.
#[test]
fn a_long_list_is_read_once_for_a_search_and_drawn_where_it_is_seen() {
    let places = places(3000);
    let mut frames = typed("h");
    take_work();
    shown(&places, true, &frames);
    let work = take_work();
    assert_eq!(work.matched, places.len(), "once, for the letter typed");
    let sight = 60 * frames.len();
    assert!((1..sight).contains(&work.placed) && (1..sight).contains(&work.drawn), "{work:?}");
    // another letter reads it again, the arrows and the frames between do not
    frames.push(vec![Event::Text("a".into())]);
    frames.extend([vec![], key(Key::ArrowDown), key(Key::ArrowUp), key(Key::ArrowUp), vec![]]);
    shown(&places, true, &frames);
    assert_eq!(take_work().matched, places.len() * 2);
}

/// A menu's own rows out of sight take their room alone.
#[test]
fn a_searched_menu_of_a_set_width_draws_the_rows_in_sight() {
    let places = places(300);
    let frames = typed("harbour");
    take_work();
    shown(&places, false, &frames);
    assert!((60..60 * frames.len()).contains(&take_work().drawn));
}

/// Nothing typed, a list is as wide as the menu of its rows.
#[test]
fn a_long_list_is_as_wide_as_its_rows() {
    let p = crate::theme::Theme::default().palette();
    let places = places(60);
    let entry = |at: usize| {
        places.get(at).map(|place| Entry {
            label: &place.name,
            folders: "",
            asset: place.asset,
        })
    };
    let list = LongList {
        id: "places",
        icon: "map",
        enabled: true,
        version: Version::of(1, &places),
        entry: &entry,
    };
    let width = |as_list: bool| {
        let mut run = Frames::new();
        let ctx = run.ctx.clone();
        let (mut open, mut width) = (true, 0.0);
        for _ in 0..3 {
            run.run(vec![], |_| {
                popup_at(&ctx, Id::unique("places"), egui::pos2(300.0, 60.0), &mut open, &p, |ui| {
                    if as_list {
                        list.show(ui, &p);
                    } else {
                        for place in &places {
                            item(ui, &p, "map", &place.name);
                        }
                    }
                    width = ui.min_rect().width();
                });
            });
        }
        width
    };
    assert!((width(true) - width(false)).abs() < 0.5, "{} {}", width(true), width(false));
}
