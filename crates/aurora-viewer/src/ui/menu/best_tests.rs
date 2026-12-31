//! The row a [`searchable`] menu puts first and lights, for what is typed:
//! the matching is Quick Find's (`command_search::rank`).

use super::*;
use crate::ui::widgets::elide_tests::Frames;
use egui::{Event, Key, Modifiers};

/// A menu searched frame by frame.
struct Bench {
    frames: Frames,
    p: Palette,
    /// The Aurora menu's own entries, else `rows`.
    real: bool,
    rows: Vec<Row>,
    ran: Vec<&'static str>,
    texts: Vec<(String, egui::Rect)>,
}

/// An entry in the sub-menu `path`, by its name and other names.
#[derive(Clone, Copy)]
struct Row {
    path: &'static str,
    name: &'static str,
    others: &'static str,
    enabled: bool,
}

const fn row_of(path: &'static str, name: &'static str) -> Row {
    Row {
        path,
        name,
        others: "",
        enabled: true,
    }
}

impl Bench {
    fn new(rows: &[Row]) -> Self {
        let mut bench = Self {
            frames: Frames::new(),
            p: crate::theme::Theme::default().palette(),
            real: false,
            rows: rows.to_vec(),
            ran: Vec::new(),
            texts: Vec::new(),
        };
        bench.idle(3);
        bench
    }

    fn real() -> Self {
        let mut bench = Self::new(&[]);
        bench.real = true;
        bench.idle(3);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Self {
            frames,
            p,
            real,
            rows,
            ran,
            texts,
        } = self;
        let mut panels = crate::ui::Panels::from_settings(&crate::settings::Settings::default());
        let status = crate::ui::bars::islands::tests::status(true, true);
        let painted = frames.run(events, |ui| {
            let mut open = true;
            popup_at(ui.ctx(), Id::unique("best"), egui::pos2(20.0, 20.0), &mut open, p, |ui| {
                searchable(ui, p, |ui| {
                    if *real {
                        crate::ui::bars::main_menus(ui, p, &mut panels, &status, &mut crate::ui::bars::BarAction::None, false);
                    }
                    for row in rows.iter() {
                        let others: Vec<String> = row.others.split(',').filter(|name| !name.is_empty()).map(fold).collect();
                        search_path(row.path, || {
                            FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.keywords.push((f.path.len(), others))));
                            if item_if(ui, p, "", row.name, row.enabled) {
                                ran.push(row.name);
                            }
                            FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.keywords.pop()));
                        });
                    }
                });
            });
        });
        *texts = painted.into_iter().map(|t| (t.source, t.rect)).collect();
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn type_in(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.idle(3);
    }

    fn clear(&mut self) {
        self.press(Key::A, Modifiers::COMMAND);
        self.press(Key::Backspace, Modifiers::NONE);
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        let stroke = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![stroke(true), stroke(false)]);
        self.idle(1);
    }

    /// The names of the rows as they stand, from the top.
    fn names(&self) -> Vec<&'static str> {
        let mut found: Vec<(f32, &'static str)> = Vec::new();
        for row in &self.rows {
            found.extend(
                self.texts
                    .iter()
                    .filter(|(text, _)| text == row.name)
                    .map(|(_, rect)| (rect.top(), row.name)),
            );
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.dedup();
        found.into_iter().map(|(_, name)| name).collect()
    }
}

const ROWS: [Row; 8] = [
    row_of("Me", "Sitting down"),
    row_of("Me", "My home page"),
    row_of("World", "Mini-map options"),
    row_of("World", "World map"),
    Row {
        others: "atlas,parcel borders",
        ..row_of("World", "Property lines")
    },
    row_of("World", "Map"),
    Row {
        enabled: false,
        ..row_of("World", "Homestead")
    },
    row_of("", "Home"),
];

#[test]
fn the_closest_row_comes_first_and_enter_runs_it() {
    for (typed, names) in [
        // the whole name, though others have the word before it
        ("map", &["Map", "Mini-map options", "World map"][..]),
        ("home", &["Home", "My home page", "Homestead"]),
        // the start of a word before the middle of one
        ("lin", &["Property lines"]),
        ("op", &["Mini-map options", "Property lines"]),
        // another name, all of it
        ("atlas", &["Property lines"]),
        // the menus' own order between rows as close
        ("world", &["World map", "Mini-map options", "Property lines", "Map", "Homestead"]),
        // by its letters, only where nothing is found as typed
        ("wmap", &["World map"]),
        ("mmopt", &["Mini-map options"]),
        // one letter off
        ("proprty", &["Property lines"]),
        ("zzz", &[]),
    ] {
        let mut b = Bench::new(&ROWS);
        b.type_in(typed);
        assert_eq!(b.names(), names, "{typed}");
        assert_eq!(lit().as_deref(), names.first().copied(), "{typed}");
        b.press(Key::Enter, Modifiers::NONE);
        assert_eq!(b.ran, names.first().copied().into_iter().collect::<Vec<_>>(), "{typed}");
    }
}

/// The arrows go through the rows as they stand, whatever their menus say.
#[test]
fn the_arrows_start_at_the_row_on_top() {
    let mut b = Bench::new(&ROWS);
    b.type_in("map");
    let mut seen = Vec::new();
    for _ in 0..4 {
        seen.extend(lit());
        b.press(Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(seen, ["Map", "Mini-map options", "World map", "Map"]);
    b.press(Key::ArrowUp, Modifiers::NONE);
    b.press(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(lit().as_deref(), Some("World map"));
    b.press(Key::Enter, Modifiers::NONE);
    assert_eq!(b.ran, ["World map"]);
}

/// Enter pressed with the last letter waits for the rows of that query, and
/// the row on top is the one it runs; right after it too.
#[test]
fn enter_with_the_last_letter_runs_the_row_that_comes_on_top() {
    for (typed, ran) in [("map", "Map"), ("wmap", "World map"), ("proprty", "Property lines")] {
        let mut b = Bench::new(&ROWS);
        let enter = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        b.frame(vec![Event::Text(typed.to_owned()), enter.clone()]);
        b.idle(3);
        assert_eq!(b.ran, [ran], "{typed}");
        let mut b = Bench::new(&ROWS);
        b.frame(vec![Event::Text(typed.to_owned())]);
        b.frame(vec![enter]);
        b.idle(3);
        assert_eq!(b.ran, [ran], "{typed}, the frame after");
    }
}

/// A greyed row does not stand above the one Enter runs.
#[test]
fn a_greyed_row_comes_after_the_one_on_top() {
    let greyed = Row {
        enabled: false,
        ..row_of("Me", "Pose stand")
    };
    for typed in ["stand", "stnd", "std"] {
        let mut b = Bench::new(&[greyed, row_of("Me", "Stand up")]);
        b.type_in(typed);
        assert_eq!(b.names(), ["Stand up", "Pose stand"], "{typed}");
        assert_eq!(lit().as_deref(), Some("Stand up"), "{typed}");
    }
}

/// The path of the row on top is above it, and the others of that path that
/// come right after stand under the same heading.
#[test]
fn the_row_on_top_has_its_path_above_it() {
    let mut b = Bench::new(&ROWS);
    b.type_in("map");
    let tops = |b: &Bench, name: &str| -> Vec<f32> {
        b.texts
            .iter()
            .filter(|(text, _)| text == name)
            .map(|(_, rect)| rect.top())
            .collect()
    };
    let heading = "World".ui_upper().to_string();
    let headings = tops(&b, &heading);
    assert_eq!(headings.len(), 1, "{:?}", b.texts);
    assert!(headings[0] < tops(&b, "Map")[0]);
    b.clear();
    b.type_in("home");
    // (at the top level: none above it, and Me's comes after it)
    let me = tops(&b, &"Me".ui_upper().to_string());
    assert!(tops(&b, "Home")[0] < me[0] && me[0] < tops(&b, "My home page")[0], "{:?}", b.texts);
}

/// The row on top stays where it is while more of its name is typed.
#[test]
fn the_row_on_top_stands_still_while_its_name_is_typed() {
    let mut b = Bench::new(&ROWS);
    b.type_in("wo");
    let at = |b: &Bench| b.texts.iter().find(|(text, _)| text == "World map").map(|(_, rect)| rect.min);
    let before = at(&b).expect("on top");
    for letter in ["r", "l", "d", " ", "m"] {
        b.frame(vec![Event::Text(letter.to_owned())]);
        assert_eq!(at(&b), Some(before), "{letter:?}");
        b.idle(2);
        assert_eq!(at(&b), Some(before), "{letter:?}");
    }
}

/// "log" and Enter does not leave, and a menu's name takes no avatar away.
#[test]
fn what_leaves_or_hides_is_on_top_by_its_whole_name_only() {
    let (out, types) = (aurora_i18n::tr!("ui-bars-log-out"), aurora_i18n::tr!("render-types-menu"));
    let start: String = out.chars().take(1).collect();
    let other: &'static str = format!("Zz{start}").leak();
    let leaving = [row_of("Me", out), row_of("World", other)];
    let hiding = [row_of(types, "Avatars"), row_of("World", "All avatars")];
    for (rows, typed, first) in [
        (&leaving, start.as_str(), other),
        (&leaving, out, out),
        (&hiding, "avatars", "All avatars"),
    ] {
        let mut b = Bench::new(rows);
        b.type_in(typed);
        assert_eq!(lit().as_deref(), Some(first), "{typed}");
        assert_eq!(b.names().first(), Some(&first), "{typed}");
    }
}

/// Letters in order never find what leaves or hides, even alone.
#[test]
fn letters_in_order_find_nothing_that_leaves_or_hides() {
    let lit_by = |typed: &str, path, name| {
        let mut b = Bench::new(&[row_of(path, name)]);
        b.type_in(typed);
        lit()
    };
    let types = aurora_i18n::tr!("render-types-menu");
    assert_eq!(lit_by("qrtuv", "Me", "Qrs tuvw").as_deref(), Some("Qrs tuvw"));
    assert_eq!(lit_by("qrtuv", types, "Qrs tuvw"), None);
    let out = aurora_i18n::tr!("ui-bars-log-out");
    if out == "Log out" {
        assert_eq!(lit_by("lgou", "Me", out), None);
    }
}

/// Every command of the Aurora menu that can be run is on top, or shares its
/// name with the one that is, once its name is typed; in every language.
#[test]
fn every_command_is_found_by_its_whole_name() {
    let mut b = Bench::real();
    // (by each letter of the names met, whatever the script)
    let mut names = std::collections::BTreeSet::new();
    let mut letters: Vec<char> = aurora_i18n::tr!("common-world").chars().collect();
    let mut at = 0;
    while at < letters.len() && names.len() < 150 {
        b.clear();
        b.type_in(&letters[at].to_string());
        at += 1;
        for (path, label) in listed() {
            letters.extend(
                path.iter()
                    .chain([&label])
                    .flat_map(|text| text.chars())
                    .filter(|c| c.is_alphanumeric()),
            );
            names.insert(label);
        }
        let mut seen = std::collections::HashSet::new();
        letters.retain(|c| seen.insert(*c));
    }
    assert!(names.len() > 100, "{}", names.len());
    let mut wrong = Vec::new();
    let mut greys = 0;
    for name in &names {
        let typed = command_search::called(name);
        let same = |label: Option<String>| label.is_some_and(|label| fold(command_search::called(&label)) == fold(typed));
        b.clear();
        b.type_in(typed);
        let first = lit();
        if same(first.clone()) {
            continue;
        }
        // (a greyed one is listed, and no arrow lights it)
        let rows = listed();
        let mut lights = false;
        for _ in 0..rows.len() {
            b.press(Key::ArrowDown, Modifiers::NONE);
            lights |= same(lit());
        }
        if lights || !rows.iter().any(|(_, label)| label == name) {
            wrong.push(format!("{name}: {first:?}"));
        }
        greys += 1;
    }
    assert!(wrong.is_empty(), "{} of {}: {wrong:#?}", wrong.len(), names.len());
    assert!(greys < names.len() / 5, "{greys} greyed of {}", names.len());
}
