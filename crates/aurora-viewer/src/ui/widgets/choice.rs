//! The drop-down lists. egui opens a list where it was last scrolled, at
//! first its top, and shows about six entries: a current choice further down
//! is out of sight. These lists open with it in view. (Firestorm's lists grow
//! up to about the window's height instead: LLComboBox::showList.)

use crate::ui::{bar_scale, scroll_area::ScrollArea};
use egui::{Align, Id, IntoAtoms, Key, LayerId, PopupCloseBehavior, Rect, Response, Ui, UiBuilder, style::ScrollAnimation};

/// A drop-down list whose entries are drawn with `choice_value`,
/// `choice_label` or `reveal_choice`.
pub trait ChoiceList {
    /// `ComboBox::show_ui`, in a scroll area of our own when the entries do
    /// not all fit. egui lays an opening list out once unseen; its own area
    /// takes a scroll asked for there as an animation, one layout late: the
    /// first frame seen would show the list where it was before. Without
    /// animation the list is in place when that layout ends. (A height or a
    /// close behaviour given to the `ComboBox` has no effect.)
    fn show_choices<R>(self, ui: &mut Ui, choices: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
}

/// The open list, its last frame.
#[derive(Clone, Copy)]
struct Open {
    list: LayerId,
    /// Its entries all fitted, from its unseen layout on.
    fits: bool,
    /// Its scroll bar, if any, in the points of its layer (a list opened from
    /// a bar has the bars' scale).
    bar: Rect,
}

impl ChoiceList for egui::ComboBox<'_> {
    fn show_choices<R>(self, ui: &mut Ui, choices: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let height = ui.spacing().combo_height;
        let key = Id::unique("the open choice list");
        let last = ui.data(|d| d.get_temp::<Open>(key));
        // a click on the bar (its arrow buttons, its track) scrolls, only
        // elsewhere does it close the list
        let on_bar =
            last.is_some_and(|o| o.bar.is_positive() && bar_scale::pointer_in(ui.ctx(), o.list).is_some_and(|at| o.bar.contains(at)));
        let close = if on_bar {
            PopupCloseBehavior::CloseOnClickOutside
        } else {
            PopupCloseBehavior::CloseOnClick
        };
        self.height(f32::INFINITY).close_behavior(close).show_ui(ui, |ui| {
            let mut open = Open {
                list: ui.layer_id(),
                fits: false,
                bar: Rect::NOTHING,
            };
            // egui's area gives its room rounded to whole pixels: a list that
            // fits, a hair short of it, would show a bar
            let room = ui.clip_rect().height();
            let inner = if !ui.is_sizing_pass() && last.is_some_and(|o| o.list == open.list && o.fits) {
                let (inner, fits) = all_in_view(ui, height.min(room), choices);
                open.fits = fits;
                inner
            } else {
                ui.set_max_height(room);
                let list = ScrollArea::vertical().animated(false).max_height(height).show(ui, choices);
                if list.content_size.y > list.inner_rect.height() {
                    open.bar = list.inner_rect;
                    open.bar.min.x = open.bar.max.x;
                    open.bar.max.x += ui.spacing().scroll.allocated_width();
                } else {
                    // (only from here: a list that grew keeps its area, also
                    // when it is short again, until it is closed)
                    open.fits = ui.is_sizing_pass();
                }
                list.inner
            };
            ui.data_mut(|d| d.insert_temp(key, open));
            inner
        })
    }
}

/// The entries of a list without a scroll area of ours, and whether they
/// still fit in `room`; the frame in which they no longer do shows the first
/// ones. They keep the ids they have in the area (egui puts its content in a
/// child, in a frame), and so the keyboard, when the list goes over to it.
fn all_in_view<R>(ui: &mut Ui, room: f32, choices: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let mut list = ui.new_child(UiBuilder::new()).new_child(UiBuilder::new());
    let bottom = list.min_rect().top() + room;
    let mut clip = list.clip_rect();
    clip.max.y = clip.max.y.min(bottom);
    list.set_clip_rect(clip);
    let inner = choices(&mut list);
    let mut entries = list.min_rect();
    let fits = entries.height() <= room;
    entries.max.y = entries.max.y.min(bottom);
    ui.advance_cursor_after_rect(entries);
    (inner, fits)
}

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

/// For an entry drawn another way. The scroll to the current choice is asked
/// for only in the unseen layout of an opening list (its sizing pass): it
/// never moves a list the user is scrolling.
pub fn reveal_choice(ui: &Ui, entry: &Response, current: bool) {
    let opens_on = current && ui.is_sizing_pass();
    // what the arrows reach stays in view too
    let reached = entry.gained_focus() && !ui.clip_rect().contains_rect(entry.rect);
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
