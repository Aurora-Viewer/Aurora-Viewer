//! What answers the text typed, before what it finds.

use super::*;

/// The strings that follow `call` in `code`.
fn arguments<'a>(code: &'a str, call: &'a str) -> impl Iterator<Item = &'a str> {
    code.split(call).skip(1).filter_map(|rest| rest.split('"').next())
}

#[test]
fn a_result_is_first_and_lit_and_enter_copies_it() {
    let mut b = Bench::new();
    b.type_in("1+1");
    assert_eq!(b.lit(), "= 2");
    b.press(Key::Enter);
    let copied = Action::Copy {
        text: "2".to_owned(),
        shown: "2".to_owned(),
    };
    assert_eq!(b.action, Some(copied));
    assert!(!b.search.is_open());
    assert!(b.search.usage.most_used(usage::now()).is_empty(), "what is typed is never kept");
}

#[test]
fn a_result_follows_what_is_typed() {
    let mut b = Bench::new();
    b.type_in("2");
    assert!(!b.lit().starts_with('='), "a number is a search");
    b.type_in("*3");
    assert_eq!(b.lit(), "= 6");
    b.type_in("+");
    assert!(!b.lit().starts_with('='), "not finished");
    b.type_in("4");
    assert_eq!(b.lit(), "= 10");
    b.clear();
    assert_eq!(b.lit(), "");
}

/// What fits the same letters stays under it, and the arrows reach it.
#[test]
fn what_is_found_stays_under_the_result() {
    let mut b = Bench::new();
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: "Club 24-7".to_owned(),
        asset: uuid::Uuid::from_u128(1),
        favorite: false,
        folders: "Trips".into(),
    }];
    b.type_in("24-7");
    b.idle(20);
    // (to go there, and on the map)
    assert_eq!(b.search.list.names(), ["= 17", "Club 24-7", "Club 24-7"]);
    b.press(Key::ArrowDown);
    assert_eq!(b.lit(), "Club 24-7");
}

/// None of the words the palette is known and tried with is math.
#[test]
fn words_stay_a_search() {
    let mut words: Vec<&str> = arguments(include_str!("../list_tests.rs"), "type_in(\"").collect();
    assert!(words.len() > 10, "{words:?}");
    words.extend(["sit", "sun", "pi", "sin", "log", "e", "2", "-", "+", "=", "3d", "x-street", ":inv"]);
    for word in words {
        assert_eq!(super::super::calc::answer(word), None, "{word}");
    }
}
