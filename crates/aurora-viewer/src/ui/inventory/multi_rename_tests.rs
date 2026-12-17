use super::*;

/// The inventory name limit, in characters (`rules::clean_name`).
const MAX: usize = 63;

fn rename(names: &[&str]) -> MultiRename {
    MultiRename::new(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| (Uuid::from_u128(i as u128 + 1), (*n).to_owned())),
        MAX,
    )
}

fn texts(m: &MultiRename) -> Vec<&str> {
    m.rows.iter().map(|r| r.text.as_str()).collect()
}

fn type_in(m: &mut MultiRename, s: &str) {
    m.apply(&Edit::Insert(s.to_owned()));
}

#[test]
fn a_prefix_goes_on_every_name() {
    let mut m = rename(&["Kiss red", "Kiss pink"]);
    m.apply(&Edit::Home);
    type_in(&mut m, "v2 ");

    assert_eq!(texts(&m), ["v2 Kiss red", "v2 Kiss pink"]);
}

#[test]
fn a_suffix_goes_after_names_of_different_lengths() {
    let mut m = rename(&["Kiss", "Kiss glossy"]);
    type_in(&mut m, " (tattoo)");

    assert_eq!(texts(&m), ["Kiss (tattoo)", "Kiss glossy (tattoo)"]);
}

#[test]
fn each_caret_stops_at_its_own_ends() {
    let mut m = rename(&["ab", "abcd"]);
    for _ in 0..3 {
        m.apply(&Edit::Left);
    }
    type_in(&mut m, "_");

    assert_eq!(texts(&m), ["_ab", "a_bcd"], "the short name's caret stops at 0");
}

#[test]
fn backspace_and_delete_stop_at_the_edges() {
    let mut m = rename(&["a", "abc"]);
    m.apply(&Edit::Backspace);
    m.apply(&Edit::Backspace);
    assert_eq!(texts(&m), ["", "a"]);

    m.apply(&Edit::Home);
    m.apply(&Edit::Delete);
    m.apply(&Edit::Delete);
    assert_eq!(texts(&m), ["", ""]);
}

#[test]
fn words_jump_per_row() {
    let mut m = rename(&["Kiss red v1", "Kiss v1"]);
    m.apply(&Edit::WordLeft);
    m.apply(&Edit::WordLeft);
    type_in(&mut m, "old ");

    assert_eq!(texts(&m), ["Kiss old red v1", "old Kiss v1"]);

    m.apply(&Edit::Home);
    m.apply(&Edit::WordRight);
    type_in(&mut m, "!");
    assert_eq!(texts(&m), ["Kiss! old red v1", "old! Kiss v1"]);
}

#[test]
fn carets_move_by_letters_not_bytes() {
    let mut m = rename(&["Café", "キス"]);
    m.apply(&Edit::Left);
    type_in(&mut m, "-");

    assert_eq!(texts(&m), ["Caf-é", "キ-ス"]);
}

#[test]
fn a_full_name_takes_nothing_while_the_others_do() {
    let full = "x".repeat(MAX);
    let mut m = rename(&[&full, "short"]);
    type_in(&mut m, "!!");

    assert_eq!(m.rows[0].text, full);
    assert_eq!(m.rows[1].text, "short!!");
}

#[test]
fn an_insert_stops_at_the_limit_in_letters() {
    let near = "é".repeat(MAX - 1);
    let mut m = rename(&[&near]);
    type_in(&mut m, "éé");

    assert_eq!(m.rows[0].text.chars().count(), MAX, "one more letter fits, not two");
}

#[test]
fn only_changed_non_blank_names_are_renamed() {
    let mut m = rename(&["Same", "Gone", "Kiss"]);
    m.rows[1].text.clear();
    m.rows[2].text = "  Kiss v2  ".into();

    assert_eq!(m.renames(), [(Uuid::from_u128(3), "Kiss v2".to_owned())]);
}
