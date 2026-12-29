//! Lines whose words are longer in some languages.

use super::{fit_buttons, segmented_in_room, shared_width};

/// The width of buttons with `labels` in `room`, each with its gap, and the
/// size of their letters; none when they do not fit on one line.
fn line(labels: &[&str], room: f32) -> Option<(f32, f32)> {
    let ctx = egui::Context::default();
    let mut got = None;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.horizontal(|ui| {
            let padding = ui.spacing().button_padding;
            let Some(size) = fit_buttons(ui, labels, 12.0, room) else {
                assert_eq!(ui.spacing().button_padding, padding, "the sides stay as they were");
                return;
            };
            let gap = ui.spacing().item_spacing.x;
            let width = labels
                .iter()
                .map(|label| ui.button(egui::RichText::new(*label).size(size)).rect.width() + gap)
                .sum();
            got = Some((width, size));
        });
    });
    out.textures_delta.clear();
    got
}

#[test]
fn buttons_give_up_their_sides_then_the_size_of_their_letters() {
    let labels = ["New script", "Reset", "Refresh"];
    let (whole, size) = line(&labels, 1000.0).unwrap();
    assert_eq!(size, 12.0);
    assert_eq!(line(&labels, whole), Some((whole, 12.0)), "they fit as they are");
    // a little less room comes from the sides alone
    let (width, size) = line(&labels, whole - 6.0).unwrap();
    assert!(width <= whole - 5.0, "{width} of {whole}");
    assert_eq!(size, 12.0);
    let (width, size) = line(&labels, whole * 0.8).unwrap();
    assert!(width <= whole * 0.8 + 1.0, "{width} of {whole}");
    assert!((9.6..12.0).contains(&size), "{size}");
    // never too small to read
    assert_eq!(line(&labels, whole * 0.5), None);
}

#[test]
fn the_longest_texts_of_a_line_give_way_first() {
    assert_eq!(shared_width(vec![30.0, 40.0], 70.0), None);
    assert_eq!(shared_width(vec![90.0, 20.0], 80.0), Some(60.0));
    assert_eq!(shared_width(vec![50.0, 60.0, 10.0], 90.0), Some(40.0));
    assert_eq!(shared_width(vec![50.0], -5.0), Some(0.0));
    assert_eq!(shared_width(Vec::new(), 0.0), None);
}

#[test]
fn a_side_by_side_choice_stands_closer_where_its_words_are_too_long() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let options = [("Potato", true), ("Low", true), ("Medium", true)];
    let width = |room: f32| {
        let mut got = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| {
                segmented_in_room(ui, &p, &mut 0, &options, &[], room);
                got = ui.min_rect().width();
            });
        });
        out.textures_delta.clear();
        got
    };
    let whole = width(1000.0);
    assert!((width(whole - 30.0) - (whole - 30.0)).abs() < 1.0);
    // no use to squeeze what stays too wide
    assert_eq!(width(whole - 60.0), whole);
}
