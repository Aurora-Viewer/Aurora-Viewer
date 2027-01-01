//! The help of the palette: every word it proposes brings what its line
//! says, and nothing before its own Enter.

use super::super::help::{EXAMPLES, Now, Typed};
use super::*;
use std::time::{Duration, Instant};

const PLACE: &str = "Harbor of the old lighthouse";

/// Frames until a press after the one that chose a word counts.
const A_WHILE: usize = 40;

/// With a saved place, and a timer that runs.
fn bench() -> Bench {
    let mut b = Bench::new();
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: PLACE.to_owned(),
        asset: Uuid::from_u128(7),
        favorite: true,
        folders: String::new(),
    }];
    b.search.timers.start(Duration::from_secs(3600), "bread".to_owned(), Instant::now());
    b.idle(20);
    b
}

fn about(b: &Bench) -> bool {
    b.text_at(tr!("command-search-help-finds")).is_some()
}

/// The middle of the `?` in the field.
fn mark(b: &Bench) -> Pos2 {
    let field = b.ctx.memory(|m| m.focused()).expect("the field has the keyboard");
    b.ctx.read_response(field.with("help")).expect("the ?").rect.center()
}

/// Every word of the table, typed: its row is the first one, and lit.
/// The key of that row stands here for each, in the order of the table.
#[test]
fn every_word_of_the_help_brings_the_row_its_line_tells_of() {
    let brings = [
        "graphics.0:draw_distance",
        "menu:common-world/common-world-map",
        // (what follows is made from the landmark)
        "place:",
        "graphics.0:draw_distance",
        // (only where there are tabs: `tabs_tests.rs` chooses it)
        "tab",
        "answer:calc",
        "answer:calc",
        "answer:timer",
        "answer:timer",
        "answer:timer",
        "answer:timer:1",
    ];
    assert_eq!(brings.len(), EXAMPLES.len());
    let mut b = bench();
    let now = Now {
        place: Some(PLACE),
        timers: true,
        tabs: false,
    };
    let mut wrong = Vec::new();
    for (example, key) in EXAMPLES.iter().zip(brings) {
        if key == "tab" {
            assert!((example.typed)(&now).is_none());
            continue;
        }
        let Some(Typed::Try(typed)) = (example.typed)(&now) else {
            panic!("{key} is not proposed");
        };
        b.search.list.set_query(&typed);
        b.idle(2);
        let list = &b.search.list;
        let first = list.names().into_iter().next();
        let right = if key.ends_with(':') {
            list.first_key().starts_with(key) && first.as_deref() == Some(typed.as_str())
        } else {
            list.first_key() == key
        };
        if !right || list.lit_name() != first {
            wrong.push(format!("{typed}: {key} expected, {} ({first:?}) is first", list.first_key()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Down to each word and Enter: it stands in the field and its row under
/// it, with the palette as it was otherwise.
#[test]
fn a_word_chosen_only_goes_into_the_field() {
    let mut b = bench();
    let settings = saved(&b);
    // (without the one of the tabs, not shown here)
    for n in 0..EXAMPLES.len() - 1 {
        b.clear();
        b.type_in("?");
        assert!(about(&b), "{n}");
        for _ in 0..n {
            b.press(Key::ArrowDown);
        }
        // held down, then pressed again too soon
        b.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        let Event::Key {
            key: enter,
            physical_key,
            pressed,
            modifiers,
            ..
        } = key(Key::Enter, Modifiers::NONE)
        else {
            unreachable!()
        };
        for _ in 0..A_WHILE {
            b.frame(vec![Event::Key {
                key: enter,
                physical_key,
                pressed,
                repeat: true,
                modifiers,
            }]);
        }
        b.let_go(Key::Enter);
        assert!(!about(&b) && b.search.is_open(), "{n}");
        assert!(!b.search.list.query().contains('?') && !b.search.list.query().is_empty(), "{n}");
        assert!(!b.lit().is_empty(), "{n}");
        assert!(b.action.is_none() && b.bar.is_none(), "{n}: {:?}", b.action);
        assert_eq!(saved(&b), settings, "{n}");
    }
    assert!(b.search.usage.most_used(usage::now()).is_empty());
    // the last word lists the timer: an Enter of its own stops it
    b.idle(2);
    b.press(Key::Enter);
    assert_eq!(b.action, Some(Action::StopTimer(1)));
}

#[test]
fn an_enter_pressed_twice_does_not_start_the_timer() {
    let mut b = bench();
    b.type_in("?");
    for _ in 0..6 {
        b.press(Key::ArrowDown);
    }
    b.press(Key::Enter);
    b.press(Key::Enter);
    assert_eq!(b.search.list.query(), "t 20s");
    assert!(b.action.is_none() && b.search.is_open());
    b.idle(A_WHILE);
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::StartTimer { .. })), "{:?}", b.action);
}

/// The second click of a double one lands where the help was: on a row, on
/// its control, or under the shorter list, outside the palette.
#[test]
fn a_double_click_on_a_word_does_nothing_more() {
    for word in [tr!("common-draw-distance").to_lowercase(), "1+1".to_owned(), "t 20:20".to_owned()] {
        let mut b = bench();
        let before = saved(&b);
        b.type_in("?");
        let at = b.text_at(&word).expect("the word");
        b.click(at);
        assert_eq!(b.search.list.query(), word);
        assert!(!b.lit().is_empty(), "{word}");
        b.click(at);
        b.click(pos2(at.x + 300.0, at.y));
        assert!(b.search.is_open() && b.action.is_none(), "{word}: {:?}", b.action);
        assert_eq!(saved(&b), before, "{word}");
        // then the palette is as high as its list, and a click counts again
        b.idle(A_WHILE);
        let row = b.text_at(&b.lit()).expect("the row");
        if word != tr!("common-draw-distance").to_lowercase() {
            b.click(row);
            assert!(b.action.is_some(), "{word}");
        }
    }
}

#[test]
fn the_next_letter_goes_on_after_the_word() {
    for clicks in 0..3 {
        let mut b = bench();
        b.type_in("?");
        let at = b.text_at("1+1").expect("the word");
        if clicks == 0 {
            for _ in 0..4 {
                b.press(Key::ArrowDown);
            }
            b.press(Key::Enter);
        }
        for _ in 0..clicks {
            b.click(at);
        }
        b.type_in("0");
        assert_eq!(b.search.list.query(), "1+10", "{clicks}");
        assert_eq!(b.lit(), "= 11", "{clicks}");
    }
}

#[test]
fn escape_leaves_the_field_as_it_was_then_closes() {
    // typed
    let mut b = bench();
    b.type_in("？");
    assert!(about(&b), "full width too");
    b.press(Key::Escape);
    assert!(!about(&b) && b.search.is_open());
    assert_eq!(b.search.list.query(), "");
    b.press(Key::Escape);
    assert!(!b.search.is_open());

    // from the button, over a query and its lit row
    let mut b = bench();
    b.type_in("e");
    b.press(Key::ArrowDown);
    let lit = b.lit();
    let at = mark(&b);
    b.click(at);
    assert!(about(&b));
    assert_eq!(b.search.list.query(), "e");
    // (as the app hears a real one)
    b.search.escape(&b.ctx.clone());
    b.idle(3);
    assert!(!about(&b) && b.search.is_open());
    assert_eq!((b.search.list.query(), b.lit()), ("e", lit));
    // the button shows it and hides it
    b.click(at);
    assert!(about(&b));
    b.click(at);
    assert!(!about(&b));
    b.search.escape(&b.ctx.clone());
    assert!(!b.search.is_open());
}

#[test]
fn a_letter_more_is_a_search_and_the_menus_come_back() {
    let mut b = bench();
    b.type_in("?");
    b.type_in("e");
    assert!(!about(&b), "?e");
    b.clear();
    b.type_in("?");
    b.menus = true;
    b.idle(2);
    assert!(about(&b) && b.text_at(tr!("common-preferences")).is_none(), "in place of the menus");
    b.press(Key::Escape);
    b.idle(2);
    assert!(b.text_at(tr!("common-preferences")).is_some());
}

/// What the viewer has nothing for is not proposed.
#[test]
fn without_a_place_or_a_timer_the_help_proposes_none() {
    let mut b = Bench::new();
    b.type_in("?");
    assert!(b.text_at(tr!("command-search-help-place")).is_none());
    // `t` is told of all the same, and not chosen
    let at = b.text_at("t").expect("the line of t");
    b.click(at);
    assert!(about(&b));
    // the last word is the one before it
    b.press(Key::ArrowUp);
    b.press(Key::Enter);
    assert!(b.search.list.query().starts_with("t 5m "));
}

/// It fits the 9 rows of the list; with a larger text it scrolls, to what is
/// only read too.
#[test]
fn the_help_fits_the_list_and_scrolls_with_a_larger_text() {
    let visible = |b: &Bench, text: &str| {
        let palette = b.ctx.memory(|m| m.area_rect(popup_id())).expect("the palette");
        let at = b.text_at(text).unwrap_or_else(|| panic!("{text}"));
        palette.contains(at)
    };
    let mut b = bench();
    b.type_in("?");
    b.idle(5);
    let (first, last) = (tr!("command-search-help-finds"), tr!("command-search-help-escape"));
    let palette = b.ctx.memory(|m| m.area_rect(popup_id())).expect("the palette").height();
    let most = 9.0 * 40.0 + 45.0;
    assert!(visible(&b, first) && visible(&b, last), "{palette}");
    assert!(palette < most, "{palette}");

    let mut b = bench();
    crate::theme::Theme::default().apply(&b.ctx, 2.0);
    b.size.y = 700.0;
    b.type_in("?");
    b.idle(5);
    assert!(visible(&b, first) && !visible(&b, last), "it scrolls");
    b.press(Key::ArrowUp);
    b.idle(40);
    assert!(visible(&b, last), "to the end with the last word");
    b.press(Key::ArrowDown);
    b.idle(40);
    assert!(visible(&b, first), "and back");
}

/// A word that goes while it is lit: Enter takes no other one, and the arrows
/// go on from its place.
#[test]
fn enter_takes_no_other_word_than_the_lit_one() {
    // the timer ends while `t`, the last word, is lit
    let mut b = bench();
    b.type_in("?");
    b.press(Key::ArrowUp);
    b.search.timers.stop(1);
    b.idle(20);
    b.press(Key::Enter);
    assert!(about(&b), "{}", b.search.list.query());
    b.press(Key::ArrowUp);
    b.press(Key::Enter);
    assert!(b.search.list.query().starts_with("t 5m "), "{}", b.search.list.query());

    // a word above the lit one goes
    let mut b = bench();
    b.type_in("?");
    for _ in 0..4 {
        b.press(Key::ArrowDown);
    }
    b.places.clear();
    b.idle(40);
    assert!(b.text_at(PLACE).is_none());
    b.press(Key::Enter);
    assert_eq!(b.search.list.query(), "1+1");

    // the lit place goes: down is the word that moved up into its line
    let mut b = bench();
    b.type_in("?");
    b.press(Key::ArrowDown);
    b.press(Key::ArrowDown);
    b.places.clear();
    b.idle(40);
    b.press(Key::Enter);
    assert!(about(&b), "{}", b.search.list.query());
    b.press(Key::ArrowDown);
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    assert_eq!(b.search.list.query(), "1+1");
}

/// A saved place named like a command, or like a setting used often, does not
/// come first under its name: another one is proposed, or none.
#[test]
fn a_place_is_proposed_only_if_its_name_brings_it_first() {
    let place = |n: u128, name: &str| crate::world::landmarks::SavedPlace {
        name: name.to_owned(),
        asset: Uuid::from_u128(n),
        favorite: true,
        folders: String::new(),
    };
    let taken = [tr!("common-world-map"), tr!("common-draw-distance")];
    let mut b = bench();
    b.type_in(taken[1]);
    let setting = b.search.list.first_key().to_owned();
    for _ in 0..5 {
        b.search.usage.record(&setting, usage::now());
    }
    b.places = vec![place(1, taken[0]), place(2, taken[1]), place(3, PLACE)];
    b.idle(40);
    for name in taken {
        b.search.list.set_query(name);
        b.idle(2);
        assert!(!b.search.list.first_key().starts_with("place:"), "{name}");
    }
    b.clear();
    b.type_in("?");
    b.press(Key::ArrowDown);
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    assert_eq!(b.search.list.query(), PLACE);
    b.idle(2);
    assert!(b.search.list.first_key().starts_with("place:"));

    b.places.truncate(2);
    b.clear();
    b.type_in("?");
    b.idle(40);
    assert!(about(&b) && b.text_at(tr!("command-search-help-place")).is_none());
}
