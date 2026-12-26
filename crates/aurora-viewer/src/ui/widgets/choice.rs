//! The entries of a drop-down list. egui opens a list where it was last
//! scrolled, at first its top, and shows about six entries: a current choice
//! further down is out of sight. These entries bring it into view as the
//! list opens. (Firestorm's lists grow up to about the window's height
//! instead: LLComboBox::showList.)

use egui::{Align, IntoAtoms, Key, Response, Ui, style::ScrollAnimation};

/// `Ui::selectable_value` for an entry of a drop-down list.
pub fn choice_value<'a, T: PartialEq>(ui: &mut Ui, value: &mut T, choice: T, label: impl IntoAtoms<'a>) -> Response {
    let current = *value == choice;
    let entry = ui.selectable_value(value, choice, label);
    reveal_choice(ui, &entry, current);
    if current {
        arrows_from(ui, &entry);
    }
    entry
}

/// `Ui::selectable_label` for an entry of a drop-down list.
pub fn choice_label<'a>(ui: &mut Ui, current: bool, label: impl IntoAtoms<'a>) -> Response {
    let entry = ui.selectable_label(current, label);
    reveal_choice(ui, &entry, current);
    if current {
        arrows_from(ui, &entry);
    }
    entry
}

/// For an entry drawn another way. egui lays a popup out once, unseen, each
/// time it opens (its sizing pass): asked for then only, the scroll to the
/// current choice never moves a list the user is scrolling.
pub fn reveal_choice(ui: &Ui, entry: &Response, current: bool) {
    let in_view = ui.clip_rect().contains_rect(entry.rect);
    let opens_on = current && ui.is_sizing_pass();
    if current {
        let (opened, pass) = (entry.id.with("list opened"), ui.cumulative_pass_nr_for(egui::ViewportId::ROOT));
        if opens_on {
            ui.data_mut(|d| d.insert_temp(opened, pass));
        } else if !in_view && ui.data(|d| d.get_temp::<u64>(opened)).is_some_and(|before| before + 1 == pass) {
            // egui scrolls the list for the pass after this one: this one,
            // the first to be seen, would show it where it was before
            ui.ctx().request_discard("a list opens on its current choice");
        }
    }
    // what the arrows reach stays in view too
    let reached = entry.gained_focus() && !in_view;
    if opens_on || reached {
        entry.scroll_to_me_animation(current.then_some(Align::Center), ScrollAnimation::none());
    }
}

/// The first arrow pressed in an open list goes to the entry beside the
/// current choice, `entry`: egui goes on from the entry that has the
/// keyboard and, while the list's button or nothing has it, to the first or
/// the last.
fn arrows_from(ui: &Ui, entry: &Response) {
    let arrow = |i: &egui::InputState| i.modifiers.is_none() && (i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp));
    let not_in_yet = |m: &egui::Memory| m.focused().is_none_or(|button| button.with("popup") == entry.layer_id.id);
    if !ui.is_sizing_pass() && entry.enabled() && ui.input(arrow) && ui.memory(not_in_yet) {
        entry.request_focus();
    }
}
