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

/// What `row` draws for `text`, in a field 100 points wide.
struct Drawn {
    frame: egui::Rect,
    text: egui::Rect,
    caret: egui::Rect,
}

const FIELD_WIDTH: f32 = 100.0;

fn drawn(text: &str, edit: &Edit, font_scale: f32) -> Drawn {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    let ctx = egui::Context::default();
    theme.apply(&ctx, font_scale);
    let mut m = rename(&[text]);
    m.apply(edit);
    let id = m.rows[0].id;
    let st = InventoryUi {
        multi_rename: Some(m),
        ..Default::default()
    };
    let mut output = Default::default();
    // the fonts of a new scale are there from the second frame on
    for _ in 0..2 {
        output = super::super::headless_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(FIELD_WIDTH);
            assert!(row(ui, &p, &st, id));
        }));
    }

    let (mut frame, mut name, mut caret) = (None, None, None);
    for clipped in output.shapes {
        match clipped.shape {
            egui::Shape::Rect(shape) => frame = Some(shape.rect),
            egui::Shape::Text(shape) => name = Some(egui::Rect::from_min_size(shape.pos, shape.galley.size())),
            egui::Shape::LineSegment { points, .. } => caret = Some(egui::Rect::from_two_pos(points[0], points[1])),
            _ => {}
        }
    }
    Drawn {
        frame: frame.expect("the field"),
        text: name.expect("the name"),
        caret: caret.expect("the caret"),
    }
}

/// A name longer than its field follows its caret, and comes back with it.
#[test]
fn the_caret_of_a_long_name_stays_in_its_field() {
    let long = "A very long inventory name that no narrow list can show whole";
    let end = drawn(long, &Edit::End, 1.0);
    assert!(end.text.width() > FIELD_WIDTH);
    assert!(end.frame.contains_rect(end.caret), "{:?} in {:?}", end.caret, end.frame);

    let home = drawn(long, &Edit::Home, 1.0);
    assert!(home.frame.contains_rect(home.caret));
    assert_eq!(home.text.left(), home.frame.left() + PAD);

    let short = drawn("Hat", &Edit::End, 1.0);
    assert_eq!(short.text.left(), short.frame.left() + PAD);
}

#[test]
fn the_field_is_as_tall_as_a_scaled_name() {
    for scale in [1.0, 2.0] {
        let d = drawn("Kiss red", &Edit::End, scale);
        assert!(d.frame.height() >= d.text.height(), "{scale}: {:?} in {:?}", d.text, d.frame);
        assert!(d.frame.contains_rect(d.caret), "{scale}");
    }
}

/// Words of a right-to-left name are drawn from the right: the caret at its
/// start is at the right of the text.
#[test]
fn the_caret_follows_a_right_to_left_name() {
    let d = drawn("\u{5e9}\u{5dc} \u{5e8}\u{5d5}", &Edit::Home, 1.0);
    assert!(d.caret.center().x > d.text.center().x, "{:?} in {:?}", d.caret, d.text);
}
