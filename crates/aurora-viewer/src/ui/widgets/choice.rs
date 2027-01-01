//! The drop-down lists. egui opens a list where it was last scrolled, at
//! first its top, and shows about six entries: a current choice further down
//! is out of sight. These lists open with it in view. (Firestorm's lists grow
//! up to about the window's height instead: LLComboBox::showList.)

use crate::ui::{bar_scale, scroll_area::ScrollArea};
use egui::{Align, Id, IntoAtoms, Key, LayerId, PopupCloseBehavior, Rect, Response, Ui, UiBuilder, style::ScrollAnimation};

/// A drop-down list whose entries are drawn with `choice_value`,
/// `choice_label`, `choice_entry` or `reveal_choice`.
pub trait ChoiceList: Sized {
    /// `ComboBox::show_ui`, in a scroll area of our own when the entries do
    /// not all fit. egui lays an opening list out once unseen; its own area
    /// takes a scroll asked for there as an animation, one layout late: the
    /// first frame seen would show the list where it was before. Without
    /// animation the list is in place when that layout ends. (A height or a
    /// close behaviour given to the `ComboBox` has no effect.)
    fn show_choices<R>(self, ui: &mut Ui, choices: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let height = ui.spacing().combo_height;
        self.show_choices_within(ui, height, choices)
    }

    /// `show_choices` for a list of another height than egui's usual one: up
    /// to `height` points, as `ComboBox::height`.
    fn show_choices_within<R>(self, ui: &mut Ui, height: f32, choices: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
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
    /// Its current choice is still to be brought into view: none of its
    /// entries was it so far (sound devices still being looked for), or they
    /// all fitted, and the user has neither scrolled nor taken the arrows.
    due: bool,
    /// Where it is scrolled, once it is seen.
    offset: Option<f32>,
}

/// Where the open list is kept.
fn open_list() -> Id {
    Id::unique("the open choice list")
}

/// The keyboard is not on an entry of the list `list` yet: its button or
/// nothing has it.
fn no_entry_has_keyboard(ui: &Ui, list: LayerId) -> bool {
    ui.memory(|m| m.focused().is_none_or(|button| button.with("popup") == list.id))
}

impl ChoiceList for egui::ComboBox<'_> {
    fn show_choices_within<R>(self, ui: &mut Ui, height: f32, choices: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let last = ui.data(|d| d.get_temp::<Open>(open_list()));
        // a click on the bar (its arrow buttons, its track) scrolls, only
        // elsewhere does it close the list
        let on_bar =
            last.is_some_and(|o| o.bar.is_positive() && bar_scale::pointer_in(ui.ctx(), o.list).is_some_and(|at| o.bar.contains(at)));
        let close = if on_bar {
            PopupCloseBehavior::CloseOnClickOutside
        } else {
            PopupCloseBehavior::CloseOnClick
        };
        let list = self.height(f32::INFINITY).close_behavior(close).show_ui(ui, |ui| {
            let last = last.filter(|o| o.list == ui.layer_id() && !ui.is_sizing_pass());
            let due = ui.is_sizing_pass() || (last.is_some_and(|o| o.due) && no_entry_has_keyboard(ui, ui.layer_id()));
            let mut open = Open {
                list: ui.layer_id(),
                fits: false,
                bar: Rect::NOTHING,
                due,
                offset: None,
            };
            // egui's area gives its room rounded to whole pixels: a list that
            // fits, a hair short of it, would show a bar
            let room = ui.clip_rect().height();
            let inner = if last.is_some_and(|o| o.fits) {
                // (no area here to scroll: the next frame has it if they no
                // longer fit)
                ui.data_mut(|d| d.insert_temp(open_list(), Open { due: false, ..open }));
                let (inner, fits) = all_in_view(ui, height.min(room), choices);
                open.fits = fits;
                inner
            } else {
                ui.data_mut(|d| d.insert_temp(open_list(), open));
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
                open.offset = (!ui.is_sizing_pass()).then_some(list.state.clamped_offset().y);
                let scrolled = last.and_then(|o| o.offset).is_some_and(|at| Some(at) != open.offset);
                let still_due = ui.data(|d| d.get_temp::<Open>(open_list())).is_some_and(|o| o.due);
                open.due = due && (open.fits || (still_due && !scrolled));
                list.inner
            };
            ui.data_mut(|d| d.insert_temp(open_list(), open));
            inner
        });
        super::drawn::note_opener(ui.ctx(), list.response.id);
        list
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
    choice_entry(ui, &entry, current);
    entry
}

/// `Ui::selectable_label` for an entry of a drop-down list.
pub fn choice_label<'a>(ui: &mut Ui, current: bool, label: impl IntoAtoms<'a>) -> Response {
    let entry = ui.selectable_label(current, label);
    choice_entry(ui, &entry, current);
    entry
}

/// For an entry drawn another way: what the two above add to it.
pub fn choice_entry(ui: &Ui, entry: &Response, current: bool) {
    reveal_choice(ui, entry, current);
    if current {
        arrows_from(ui, entry);
    }
}

/// `choice_entry` without the arrows starting from the current choice, for a
/// row that holds more than its entry. The scroll to the current choice is asked
/// for once: in the unseen layout of an opening list (its sizing pass), or
/// when the choice is found later. It never moves a list the user is
/// scrolling.
pub fn reveal_choice(ui: &Ui, entry: &Response, current: bool) {
    let opens_on = current && take_due(ui);
    // what the arrows reach stays in view too
    let reached = entry.gained_focus() && !ui.clip_rect().contains_rect(entry.rect);
    if opens_on || reached {
        entry.scroll_to_me_animation(current.then_some(Align::Center), ScrollAnimation::none());
    }
}

/// Whether the open list's current choice is still to be brought into view;
/// not any more after this.
fn take_due(ui: &Ui) -> bool {
    let open = ui.data(|d| d.get_temp::<Open>(open_list())).filter(|o| o.due);
    if let Some(open) = open {
        ui.data_mut(|d| d.insert_temp(open_list(), Open { due: false, ..open }));
    }
    open.is_some()
}

/// The first arrow pressed in an open list goes to the entry beside the
/// current choice, `entry`: egui goes on from the entry that has the
/// keyboard and, while the list's button or nothing has it, to the first or
/// the last.
fn arrows_from(ui: &Ui, entry: &Response) {
    let arrow = |i: &egui::InputState| i.modifiers.is_none() && (i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp));
    if !ui.is_sizing_pass() && entry.enabled() && ui.input(arrow) && no_entry_has_keyboard(ui, entry.layer_id) {
        entry.request_focus();
    }
}
