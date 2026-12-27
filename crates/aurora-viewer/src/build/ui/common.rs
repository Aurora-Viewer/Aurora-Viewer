// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcolorswatch.cpp, newview/llcolorswatch.h, llui/lllineeditor.cpp,
//   llui/lllineeditor.h, llmath/llmath.h, newview/llpanelobject.cpp,
//   newview/llpanelobject.h, llui/llspinctrl.cpp, llui/llspinctrl.h,
//   newview/lltexturectrl.cpp, newview/lltexturectrl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, spinner steps)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Small building blocks of the build floater: labels, Firestorm-style
//! spinners (LLSpinCtrl: drag or type, commit on release / Enter), three-
//! state check boxes, combo boxes, texture and color swatches.

use crate::theme::Palette;
use crate::ui::widgets::ChoiceList as _;
use egui::{RichText, Vec2};
use std::collections::HashMap;
use uuid::Uuid;

// Same hierarchy as the resource monitor: body/controls 12, secondary 11,
// section titles 13. Keep the theme's font families and global font scaling.
pub(super) const BODY: f32 = 12.0;
pub(super) const SMALL: f32 = 11.0;
pub(super) const TITLE: f32 = 13.0;

/// Preference text size as a layout multiplier. Below 1.0 the fixed Build
/// geometry already fits; above it, reserved strips and absolute slots must
/// grow with the faces so controls stay inside the floater.
pub(super) fn font_scale(ui: &egui::Ui) -> f32 {
    crate::ui::fonts::scale(ui.ctx()).max(1.0)
}

pub(super) fn typography(ui: &mut egui::Ui) {
    crate::ui::widgets::organization_typography(ui);
}

fn wheel_on_hover_id() -> egui::Id {
    egui::Id::unique("build-spinner-wheel-on-hover")
}

/// BuildSettings::wheel_on_hover for the number fields of this pass; the
/// build window writes it before it draws them.
pub(super) fn set_wheel_on_hover(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(wheel_on_hover_id(), on));
}

fn field_target_id() -> egui::Id {
    egui::Id::unique("build-spinner-field-target")
}

/// What the number fields of this pass edit (the selected parts and faces),
/// as a hash; the build window writes it before it draws them.
pub(super) fn set_field_target(ctx: &egui::Context, tool: &crate::build::BuildTool) {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let hasher = BuildHasherDefault::<DefaultHasher>::default();
    // (the faces are a map: its order says nothing)
    let faces = tool.faces.iter().map(|f| hasher.hash_one(f)).fold(0u64, u64::wrapping_add);
    let target = hasher.hash_one((&tool.selection, faces));
    ctx.data_mut(|d| d.insert_temp(field_target_id(), target));
}

/// Which field takes the wheel, and whether the wheel leaves its number
/// alone. On, the field under the pointer, as LLSpinCtrl::handleScrollWheel
/// (indra/llui/llspinctrl.cpp), and a field being typed in keeps its text.
/// Off, only the field clicked into: scrolling down the window over the
/// other fields scrolls it and edits nothing. Once something is typed there
/// the wheel leaves the draft alone too, until Enter or a click elsewhere.
/// A context the build window never drew keeps the Legacy Viewer's rule.
/// `edited`: the field's text was edited this pass.
fn wheel_targets(ui: &egui::Ui, r: &egui::Response, edited: bool) -> (bool, bool) {
    let on_hover = ui.data(|d| d.get_temp::<bool>(wheel_on_hover_id())).unwrap_or(true);
    if on_hover {
        return (true, r.has_focus());
    }
    let typed_id = r.id.with("build_field_typed");
    if !r.has_focus() {
        ui.data_mut(|d| d.remove::<bool>(typed_id));
        return (false, false);
    }
    let typed = ui.data(|d| d.get_temp::<bool>(typed_id)).unwrap_or(false) || edited;
    if typed {
        ui.data_mut(|d| d.insert_temp(typed_id, true));
    }
    (true, typed)
}

/// Whether this pass brings a key that edits a field's text: typed text, an
/// input method's text (being composed or committed) or its deletion, a
/// paste, a cut, Backspace or Delete.
fn edits_text(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Text(_)
                    | egui::Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::DeleteSurrounding { .. })
                    | egui::Event::Paste(_)
                    | egui::Event::Cut
                    | egui::Event::Key {
                        key: egui::Key::Backspace | egui::Key::Delete,
                        pressed: true,
                        ..
                    }
            ) || matches!(e, egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) if !text.is_empty())
        })
    })
}

/// How many times a text field said this pass that its text changed. One
/// more once a number field is drawn: its text changed, by a key that
/// [`edits_text`] cannot tell as well, Ctrl+Z or Ctrl+Y, which do nothing in
/// a field with nothing to undo. An undo that only moves the caret is
/// reported too, without a previous text: it is not counted.
fn text_changes(ui: &egui::Ui) -> usize {
    ui.ctx().output(|o| {
        o.events
            .iter()
            .filter(|e| {
                matches!(e, egui::output::OutputEvent::ValueChanged(info)
                    if info.role == egui::Role::TextInput && info.prev_text_value.is_some())
            })
            .count()
    })
}

/// How a build field's keyboard entry stands this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldEnd {
    /// Still typing, or not being typed in.
    Open,
    /// Focus moved away or Enter: send the typed value.
    Commit,
    /// Escape: drop the typed text and send nothing, as LLLineEditor and
    /// LLSpinCtrl::handleKeyHere (indra/llui/llspinctrl.cpp) revert it.
    Revert,
    /// The pass after the entry ended: egui reports lost_focus again and
    /// DragValue parses the abandoned text once more. Nothing to send.
    Repeat,
}

/// Escape pressed this pass, read from the raw input: a window drawn before
/// the build inspector may consume the key, but the field still has to know
/// that its entry was abandoned rather than committed.
pub(crate) fn escape_pressed(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.raw
            .events
            .iter()
            .any(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if !modifiers.any()))
    })
}

/// The shared end rule of every build field that commits typed text on its
/// own (spinners, name, description, sale price): one decision per entry.
pub(crate) fn field_end(ui: &egui::Ui, r: &egui::Response) -> FieldEnd {
    if !r.lost_focus() {
        return FieldEnd::Open;
    }
    let ended_id = r.id.with("build_field_ended");
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    if ui.data(|d| d.get_temp::<u64>(ended_id)).is_some_and(|ended| ended + 1 == pass) {
        return FieldEnd::Repeat;
    }
    ui.data_mut(|d| d.insert_temp(ended_id, pass));
    if escape_pressed(ui) { FieldEnd::Revert } else { FieldEnd::Commit }
}

/// What a value control did this frame: changed (live) and / or must be
/// sent (typed value, end of a drag).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edit {
    pub changed: bool,
    pub commit: bool,
    /// A number typed over a mixed ("—") field: committed even when it
    /// equals the first selected value the field holds underneath.
    pub typed_over_mixed: bool,
}

impl Edit {
    pub fn or(self, o: Edit) -> Edit {
        Edit {
            changed: self.changed || o.changed,
            commit: self.commit || o.commit,
            typed_over_mixed: self.typed_over_mixed || o.typed_over_mixed,
        }
    }
}

#[derive(Clone, Copy)]
struct SpinnerDrag {
    widget: egui::Id,
    value: f32,
    changed: bool,
}

/// The text a number field with the keyboard showed, nothing typed in it yet.
#[derive(Clone, Copy)]
struct SpinnerText {
    widget: egui::Id,
    /// The number it stands for: DragValue keeps the text while it is the same.
    value: f32,
    chars: usize,
    all_selected: bool,
}

/// Stretches a selection of a field's whole text to the text about to be
/// drawn, whatever its length: egui clamps the far end to it. The end the
/// keys move stays the same one.
fn select_to_the_end(ctx: &egui::Context, widget: egui::Id) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, widget) else {
        return;
    };
    let Some(mut range) = state.cursor.char_range() else { return };
    let far = if range.primary.index > range.secondary.index {
        &mut range.primary
    } else {
        &mut range.secondary
    };
    *far = egui::text::CCursor::new(usize::MAX);
    state.cursor.set_char_range(Some(range));
    state.store(ctx, widget);
}

/// The value a number field being typed in shows underneath its text.
#[derive(Clone, Copy)]
struct SpinnerTyping {
    widget: egui::Id,
    value: f32,
    /// What was being edited ([`set_field_target`]): a value typed for one
    /// selection is never sent to the next.
    target: u64,
    /// The last pass that drew the field being typed in.
    pass: u64,
}

/// Reads a Build number field like LLLineEditor::evaluateFloat
/// (indra/llui/lllineeditor.cpp): a plain number first, in the interface's
/// decimal separator, else the text as an LLCalc expression (`1.5+0.25`,
/// `10/3`, `2*PI`), through the port of the `calc` command. `None` leaves
/// the value as it was, like a failed evaluation in the Legacy Viewer.
pub(crate) fn parse_expression(text: &str) -> Option<f64> {
    if let Some(value) = aurora_i18n::parse_number(text) {
        return Some(value);
    }
    let value = crate::cmdline::calc::eval(text).or_else(|| {
        // A comma separator becomes the dot LLCalc reads, unless the text
        // only parses with it as a function's argument separator (above).
        let separator = aurora_i18n::tr!("number-decimal-separator");
        (separator != ".")
            .then(|| crate::cmdline::calc::eval(&text.replace(separator, ".")))
            .flatten()
    })?;
    value.is_finite().then_some(f64::from(value))
}

pub fn label(ui: &mut egui::Ui, p: &Palette, t: &str) -> egui::Response {
    ui.label(RichText::new(t).size(12.0).color(p.muted))
}

pub fn text(ui: &mut egui::Ui, p: &Palette, t: &str) -> egui::Response {
    ui.label(RichText::new(t).size(12.0).color(p.ink))
}

pub fn small(ui: &mut egui::Ui, p: &Palette, t: &str) -> egui::Response {
    ui.label(RichText::new(t).size(11.0).color(p.muted))
}

/// Section title, in the violet of the brand.
pub fn section(ui: &mut egui::Ui, p: &Palette, title: &str) {
    crate::ui::widgets::organization_section(ui, p, title);
}

/// A label of fixed width then the content (Firestorm's two-column rows).
pub fn row<R>(ui: &mut egui::Ui, p: &Palette, name: &str, width: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut out = None;
    row_dyn(ui, p, name, width, &mut crate::ui::widgets::dyn_body(body, &mut out));
    out.expect("row_dyn draws the content")
}

/// `row` for every field: one copy, not one per content
/// (`widgets::dyn_body`).
fn row_dyn(ui: &mut egui::Ui, p: &Palette, name: &str, width: f32, body: &mut dyn FnMut(&mut egui::Ui)) {
    let row_h = 20.0 * font_scale(ui);
    ui.horizontal(|ui| {
        if super::legacy::active(ui) {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_h), egui::Sense::hover());
            let mut caption = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            caption.set_clip_rect(ui.clip_rect().intersect(rect));
            caption
                .add(egui::Label::new(RichText::new(name).size(BODY).color(p.muted)).truncate())
                .on_hover_text(name);
        } else {
            ui.allocate_ui_with_layout(Vec2::new(width, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(width);
                label(ui, p, name)
            });
        }
        body(ui);
    });
}

/// LLSpinCtrl: a number to drag or type. `tentative` shows it as mixed
/// (several values selected); a number typed over the mixed value is
/// committed even when it equals the hidden first value.
pub fn spin(
    ui: &mut egui::Ui,
    v: &mut f32,
    increment: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    width: f32,
    tentative: bool,
) -> Edit {
    spin_with_min_decimals(ui, v, increment, range, decimals, width, tentative, decimals.min(5))
}

#[allow(clippy::too_many_arguments)]
pub fn spin_with_min_decimals(
    ui: &mut egui::Ui,
    v: &mut f32,
    increment: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    width: f32,
    tentative: bool,
    min_decimals: usize,
) -> Edit {
    spinner(ui, v, increment, range, decimals, width, tentative, min_decimals, true)
}

/// A position, size or rotation field: LLPanelObject::sendPosition /
/// sendScale / sendRotation (indra/newview/llpanelobject.cpp) send only a
/// value that differs from the object's, so a number typed over a mixed
/// axis that equals the primary object's sends nothing.
#[allow(clippy::too_many_arguments)]
pub fn transform_spin(
    ui: &mut egui::Ui,
    v: &mut f32,
    increment: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    width: f32,
    tentative: bool,
    min_decimals: usize,
) -> Edit {
    // LLPanelObject::getState clears forbidden transform fields, rather than
    // leaving their numbers readable in disabled controls.
    if !ui.is_enabled() {
        return empty_spin(ui, width);
    }
    spinner(ui, v, increment, range, decimals, width, tentative, min_decimals, false)
}

/// An unavailable number has no numeric widget, draft or accessible value.
pub fn empty_spin(ui: &mut egui::Ui, width: f32) -> Edit {
    let height = if super::legacy::active(ui) { 20.0 } else { 26.0 } * font_scale(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_sized([(width - 13.0).max(16.0), height], egui::Label::new("—"));
        crate::ui::widgets::step_buttons(ui, height);
    });
    Edit::default()
}

#[allow(clippy::too_many_arguments)]
fn spinner(
    ui: &mut egui::Ui,
    v: &mut f32,
    increment: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    width: f32,
    tentative: bool,
    min_decimals: usize,
    commit_typed_mixed: bool,
) -> Edit {
    // Commit-only fields are read from the object again each frame. Keep the
    // gesture's value until release, without sending intermediate server edits.
    let draft_id = ui.next_auto_id().with("build_spinner_drag");
    let draft = ui
        .data_mut(|data| {
            let draft = data.get_temp::<SpinnerDrag>(draft_id);
            data.remove::<SpinnerDrag>(draft_id);
            draft
        })
        .filter(|draft| ui.is_enabled() && (ui.ctx().is_being_dragged(draft.widget) || ui.ctx().drag_stopped_id() == Some(draft.widget)));
    // LLSpinCtrl::setValue (indra/llui/llspinctrl.cpp) leaves the text of a
    // field being typed in alone when its value changes underneath
    // (`if (!mEditor->hasFocus()) updateEditor()`). DragValue drops a typed
    // text as soon as the value it was typed over changes, and the keys
    // typed next land in the new value's text: an object update arriving
    // mid-entry (the simulator's report of the field just committed) mixed
    // digits into the number being typed (#6641). Keep the value the entry
    // started over until it ends, the pass that finds the focus gone
    // included: DragValue commits the text there (a press elsewhere in the
    // window surrenders the focus before the fields are drawn), and only
    // over the value it was typed over.
    let typing_id = ui.next_auto_id().with("build_spinner_typing");
    let held = ui.data(|data| data.get_temp::<SpinnerTyping>(typing_id));
    let target = ui.data(|data| data.get_temp::<u64>(field_target_id())).unwrap_or_default();
    // An entry started over another selection lets the keyboard go before
    // DragValue is drawn: it keeps the text typed for as long as the value
    // underneath is the same, so over an equal value of the next selection
    // the old digits would stay, and take the keys typed after them.
    if let Some(entry) = held
        && entry.target != target
    {
        ui.memory_mut(|m| m.surrender_focus(entry.widget));
    }
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let typing = held.filter(|typing| {
        ui.is_enabled() && typing.target == target && (typing.pass + 1 == pass || ui.ctx().memory(|m| m.has_focus(typing.widget)))
    });
    // the object's own value, which a typed entry is committed against
    let incoming = *v;
    if let Some(typing) = typing {
        *v = typing.value;
    }
    if let Some(draft) = draft {
        *v = draft.value;
    }
    // Until something is typed the text follows the object, and DragValue
    // keeps the selection's old length: over a longer number its last digits
    // stayed behind the first key (33.500 become 33.5001, 25 typed, 251 sent,
    // #6641). LLLineEditor::setText (indra/llui/lllineeditor.cpp) keeps a
    // text that was all selected all selected; a caret placed by hand stays.
    // Over the same number a press in progress is left alone: egui would
    // forget the word a double or triple click started from.
    let shown = *v;
    let text_id = ui.next_auto_id().with("build_spinner_text");
    let last_text = ui.data(|data| data.get_temp::<SpinnerText>(text_id));
    if typing.is_none()
        && let Some(last) = last_text
        && last.all_selected
        && (last.value != shown || !ui.input(|i| i.pointer.any_down()))
        && ui.memory(|m| m.has_focus(last.widget))
    {
        select_to_the_end(ui.ctx(), last.widget);
    }
    // LLSpinCtrl::onUpBtn (indra/llui/llspinctrl.cpp): Alt ×10, else Ctrl
    // ×0.1, else Shift ×0.01. The drag keeps its speed (increment × 0.25)
    // and only borrows the scale; arrows and the wheel scale the increment.
    let scale = crate::ui::widgets::spin_key_scale(ui.input(|i| i.modifiers));
    let speed = increment * 0.25 * scale;
    let before = *v;
    // Whether the field wrote a value this frame: a typed entry writes its
    // parsed number even when it equals the one shown underneath.
    let written = std::cell::Cell::new(false);
    // LLSpinCtrl::setValue displays server values (including megaprims)
    // unchanged; LLPanelObject::sendScale bounds only deliberate edits.
    let formatted_chars = std::cell::Cell::new(0);
    let formatter = ui.style().number_formatter.clone();
    let dv = egui::DragValue::from_get_set(|new| {
        if let Some(new) = new {
            *v = new as f32;
            written.set(true);
        }
        f64::from(*v)
    })
    .speed(speed)
    .update_while_editing(false)
    .range(range.clone())
    .clamp_existing_to_range(false)
    .custom_parser(parse_expression)
    .max_decimals(decimals)
    .min_decimals(min_decimals.min(decimals))
    .custom_formatter(|value, decimals| {
        let text = if tentative {
            "—".into()
        } else {
            formatter.format(value, decimals)
        };
        formatted_chars.set(text.chars().count());
        text
    });
    let height = if super::legacy::active(ui) { 20.0 } else { 26.0 } * font_scale(ui);
    let changes = text_changes(ui);
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let r = ui.add_sized([(width - 13.0).max(16.0), height], dv);
        let step = crate::ui::widgets::step_buttons(ui, height);
        (r, step)
    });
    let row_rect = row.response.rect;
    let (r, step) = row.inner;
    let edited = edits_text(ui) || text_changes(ui) > changes;
    // DragValue formats its number every pass, with more decimals while Shift
    // is held (Shift+Tab), but goes on showing the text it had for it.
    let chars_shown = last_text
        .filter(|last| last.widget == r.id && last.value == shown && *v == shown && !r.gained_focus())
        .map_or(formatted_chars.get(), |last| last.chars);
    // read before `data_mut`: `has_focus` takes the memory lock it holds
    let untouched = r.has_focus() && typing.is_none() && !edited;
    let all_selected = untouched
        && egui::TextEdit::load_state(ui.ctx(), r.id)
            .and_then(|state| state.cursor.char_range())
            .is_some_and(|range| {
                let chars = range.as_sorted_char_range();
                chars.start.0 == 0 && chars.end.0 == chars_shown
            });
    ui.data_mut(|data| {
        if untouched {
            data.insert_temp(
                text_id,
                SpinnerText {
                    widget: r.id,
                    value: *v,
                    chars: chars_shown,
                    all_selected,
                },
            );
        } else {
            data.remove::<SpinnerText>(text_id);
        }
    });
    // the value underneath the entry, once DragValue and the steps below
    // have written theirs (written at the end of this function)
    // Only once something is typed: a field merely focused (clicked or
    // tabbed through) shows the newer value, as LLSpinCtrl::onEditorLostFocus
    // reverts a clean editor to it, so leaving it sends nothing old.
    let keep_typing = |ui: &egui::Ui, value: f32| {
        // read before `data_mut`: `has_focus` takes the memory lock it holds
        if r.has_focus() && (typing.is_some() || edited) {
            let widget = r.id;
            ui.data_mut(|data| {
                data.insert_temp(
                    typing_id,
                    SpinnerTyping {
                        widget,
                        value,
                        target,
                        pass,
                    },
                )
            });
        } else if held.is_some() {
            ui.data_mut(|data| data.remove::<SpinnerTyping>(typing_id));
        }
    };
    // A typed draft and a drag keep the number they already own. The wheel
    // over the row is still eaten, so the panel does not jump underneath.
    // Deliberate difference: LLSpinCtrl::handleScrollWheel calls onUpBtn /
    // onDownBtn, which step from the typed text and commit it; here the
    // wheel leaves a field being typed in alone, as a spin arrow pressed
    // while typing does (the AV plan). With the window's "wheel on hover" off
    // (the default) only the field clicked into takes the wheel, and steps
    // while nothing is typed there yet (`wheel_targets`).
    let (take, typed_keeps) = wheel_targets(ui, &r, edited);
    let protect = typed_keeps || r.dragged() || r.drag_stopped() || draft.is_some();
    let wheel = crate::ui::widgets::spin_wheel(ui, row_rect, r.id, take, !protect);
    // A spin click or a drag is not a typed entry; otherwise an abandoned
    // or already ended entry writes nothing, even if DragValue parsed its
    // text again. Nor does a field left with nothing typed in it: DragValue
    // parses its shown text, rounded to the field's decimals, and would send
    // that over the object's exact value, where LLSpinCtrl::onEditorLostFocus
    // (indra/llui/llspinctrl.cpp) commits only a dirty editor.
    // (the entry kept, not `typing`: focus may have left before this pass,
    // a press in the world surrendering it)
    let clean = held.is_none() && !edited;
    // An entry started over another selection ends with it: DragValue still
    // commits its text when the focus leaves in the pass that shows the next
    // selection and the two values are equal.
    let abandoned = held.is_some_and(|entry| entry.target != target);
    if step == 0
        && wheel.scaled == 0.0
        && !r.dragged()
        && !r.drag_stopped()
        && (matches!(field_end(ui, &r), FieldEnd::Revert | FieldEnd::Repeat) || ((clean || abandoned) && r.lost_focus()))
    {
        keep_typing(ui, before);
        *v = incoming;
        return Edit::default();
    }
    let stepped = step != 0 || wheel.scaled != 0.0;
    let before_step = *v;
    if stepped {
        // LLSpinCtrl::onUpBtn: clamp_precision, then the range. Only the
        // step is rounded: a typed or dragged number keeps its own value.
        let next = before_step + increment * (step as f32 * scale + wheel.scaled);
        *v = crate::ui::widgets::clamp_precision(next, decimals).clamp(*range.start(), *range.end());
    }
    let stepped = stepped && *v != before_step;
    if r.dragged() {
        let changed = draft.is_some_and(|d| d.changed) || *v != before;
        ui.data_mut(|data| {
            data.insert_temp(
                draft_id,
                SpinnerDrag {
                    widget: r.id,
                    value: *v,
                    changed,
                },
            )
        });
    }
    let mut e = Edit {
        changed: stepped,
        commit: stepped,
        ..Edit::default()
    };
    // TextEdit also reports changed while only its uncommitted text changed.
    if r.changed() && *v != before {
        e.changed = true;
        if !r.dragged() {
            e.commit = true;
        }
    }
    // An entry typed over the value it started on (33.5 over 33.5) while an
    // object update moved the object (to 31.5) still goes to the object:
    // `before` is the held value, so compare with the object's own.
    if typing.is_some() && written.get() && !r.dragged() && *v != incoming {
        e.changed = true;
        e.commit = true;
    }
    if r.drag_stopped() {
        e.changed |= draft.is_some_and(|d| d.changed);
        e.commit = true;
    }
    // LLSpinCtrl::onEditorCommit (indra/llui/llspinctrl.cpp) commits every
    // typed entry. A mixed field shows "—" over the first selected value, so
    // typing that same value (0 % over a linkset part with one transparent
    // face) must still reach every selected face. Escape and an untouched
    // "—" write nothing.
    if commit_typed_mixed && tentative && written.get() && r.lost_focus() {
        e.changed = true;
        e.commit = true;
        e.typed_over_mixed = true;
    }
    keep_typing(ui, *v);
    // The held value is for the text alone. A field that sends nothing gives
    // back the object's own: the axes of a vector are sent together, and a
    // step on Y would put the old X back.
    if typing.is_some() && !e.changed && !r.dragged() {
        *v = incoming;
    }
    e
}

/// Integer spinner.
pub fn spin_i(ui: &mut egui::Ui, v: &mut i32, range: std::ops::RangeInclusive<i32>, width: f32) -> Edit {
    let before = *v;
    let height = if super::legacy::active(ui) { 20.0 } else { 26.0 };
    let changes = text_changes(ui);
    // The drag stays at speed 0.25. Modifiers scale arrows and the wheel
    // only; a fractional scale rounds away, so Ctrl and Shift do not step.
    let scale = crate::ui::widgets::spin_key_scale(ui.input(|i| i.modifiers)).round() as i32;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let r = ui.add_sized(
            [(width - 13.0).max(16.0), height],
            egui::DragValue::new(&mut *v)
                .update_while_editing(false)
                .custom_parser(parse_expression)
                .speed(0.25)
                .range(range.clone()),
        );
        (r, crate::ui::widgets::step_buttons(ui, height))
    });
    let row_rect = row.response.rect;
    let (r, step) = row.inner;
    let (take, typed_keeps) = wheel_targets(ui, &r, edits_text(ui) || text_changes(ui) > changes);
    let protect = typed_keeps || r.dragged() || r.drag_stopped();
    let wheel = crate::ui::widgets::spin_wheel(ui, row_rect, r.id, take, !protect);
    let delta = scale.saturating_mul(step) + wheel.integer;
    if delta == 0 && !r.dragged() && !r.drag_stopped() && matches!(field_end(ui, &r), FieldEnd::Revert | FieldEnd::Repeat) {
        *v = before;
        return Edit::default();
    }
    if delta != 0 {
        *v = v.saturating_add(delta).clamp(*range.start(), *range.end());
    }
    Edit {
        changed: (r.changed() && *v != before) || delta != 0,
        commit: delta != 0 || (r.changed() && *v != before && !r.dragged()) || r.drag_stopped(),
        ..Edit::default()
    }
}

/// Check box that can show a mixed state; returns the new value when clicked.
pub fn check(ui: &mut egui::Ui, p: &Palette, value: bool, tentative: bool, label: &str, enabled: bool) -> Option<bool> {
    let mut v = value && !tentative;
    let label = RichText::new(label).size(12.0);
    let r = ui
        .add_enabled_ui(enabled, |ui| crate::ui::widgets::checkbox_mixed(ui, p, &mut v, label, tentative))
        .inner;
    r.clicked().then_some(v)
}

/// Combo box over a list of (label, value); returns the chosen value.
pub fn combo<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    current: Option<T>,
    items: &[(&str, T)],
    width: f32,
    enabled: bool,
) -> Option<T> {
    let shown = current
        .and_then(|c| items.iter().find(|(_, v)| *v == c).map(|(l, _)| *l))
        .unwrap_or("—");
    let mut chosen = None;
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .selected_text(RichText::new(shown).size(12.0))
            .show_choices(ui, |ui| {
                for (l, v) in items {
                    if crate::ui::widgets::choice_label(ui, current == Some(*v), RichText::new(*l).size(12.0)).clicked() {
                        chosen = Some(*v);
                    }
                }
            });
    });
    chosen.filter(|c| current != Some(*c))
}

/// A texture swatch (LLTextureCtrl): the image, its caption below, a
/// "Multiple" overlay when the selected faces differ. Clicked: open the picker.
#[allow(clippy::too_many_arguments)]
pub fn swatch(
    ui: &mut egui::Ui,
    p: &Palette,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut std::collections::HashSet<Uuid>,
    id: Option<Uuid>,
    caption: &str,
    size: f32,
    multiple: bool,
    enabled: bool,
) -> egui::Response {
    ui.vertical(|ui| {
        let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
        let painter = ui.painter();
        painter.rect_filled(rect, ui.visuals().window_corner_radius, p.field);
        match id.filter(|i| !i.is_nil()) {
            Some(tex) => {
                wanted.insert(tex);
                if crate::scene::textures::is_builtin_transparent(&tex) {
                    let cell = 10.0;
                    let pixels = rect.shrink(1.0);
                    for y in 0..(pixels.height() / cell).ceil() as usize {
                        for x in 0..(pixels.width() / cell).ceil() as usize {
                            let tile =
                                egui::Rect::from_min_size(pixels.min + Vec2::new(x as f32 * cell, y as f32 * cell), Vec2::splat(cell))
                                    .intersect(pixels);
                            // Checkerboard represents transparent image pixels.
                            painter.rect_filled(tile, 0.0, if (x + y) % 2 == 0 { p.field } else { p.raised });
                        }
                    }
                } else if tex == aurora_prim::te::BLANK_TEXTURE {
                    // IMG_WHITE is an opaque white texture.
                    painter.rect_filled(
                        rect.shrink(1.0),
                        ui.visuals().window_corner_radius,
                        crate::ui::widgets::PICTURE_TINT,
                    );
                }
                match images.get(&tex) {
                    Some(t) => {
                        painter.image(
                            t.id(),
                            rect.shrink(1.0),
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            if enabled {
                                crate::ui::widgets::PICTURE_TINT
                            } else {
                                crate::ui::widgets::PICTURE_TINT_DISABLED
                            },
                        );
                    }
                    None if tex != aurora_prim::te::BLANK_TEXTURE && !crate::scene::textures::is_builtin_transparent(&tex) => {
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "…",
                            egui::FontId::proportional(12.0),
                            p.muted,
                        );
                    }
                    None => {}
                }
            }
            None => {
                // no texture: a cross like LLTextureCtrl
                let s = egui::Stroke::new(1.0, p.muted_dim);
                painter.line_segment([rect.left_top(), rect.right_bottom()], s);
                painter.line_segment([rect.right_top(), rect.left_bottom()], s);
            }
        }
        if multiple {
            crate::ui::widgets::picture_label(ui, p, rect, aurora_i18n::tr!("build-ui-common-multiple"), 11.0);
        }
        let stroke = if resp.hovered() && enabled { p.violet_light } else { p.raised };
        painter.rect_stroke(
            rect,
            ui.visuals().window_corner_radius,
            egui::Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        crate::ui::widgets::local_texture::asset(ui, p, rect, id);
        if !caption.is_empty() {
            ui.add_sized(
                [size, 14.0],
                egui::Label::new(RichText::new(caption).size(11.0).color(if enabled { p.muted } else { p.muted_dim })),
            );
        }
        resp
    })
    .inner
}

/// LLColorSwatchCtrl: clicking opens the shared color dialog. The stored
/// value is sRGB, not egui's linear-RGB color button input.
pub fn color_swatch(ui: &mut egui::Ui, p: &Palette, rgb: [f32; 3], caption: &str, size: f32, enabled: bool) -> egui::Response {
    color_swatch_sized(ui, p, rgb, caption, Vec2::splat(size), enabled)
}

/// Rectangular variant for a labelled material row; it keeps the shared picker transaction.
pub fn color_swatch_sized(ui: &mut egui::Ui, p: &Palette, rgb: [f32; 3], caption: &str, size: Vec2, enabled: bool) -> egui::Response {
    ui.vertical(|ui| {
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                let fill = if ui.is_enabled() {
                    crate::ui::color_picker::color(rgb)
                } else {
                    p.field
                };
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
                ui.painter().rect_stroke(
                    rect,
                    ui.visuals().window_corner_radius,
                    egui::Stroke::new(1.0, if response.hovered() { p.violet } else { p.raised }),
                    egui::StrokeKind::Inside,
                );
                if !ui.is_enabled() {
                    crate::ui::sheet::icon_at(ui, "lock-filled", rect.center(), 14.0, p.muted);
                }
                response.on_hover_text(aurora_i18n::tr!("color-picker-open"))
            })
            .inner;
        if !caption.is_empty() {
            ui.add_sized(
                [size.x, 14.0],
                egui::Label::new(RichText::new(caption).size(11.0).color(if enabled { p.muted } else { p.muted_dim })),
            );
        }
        response
    })
    .inner
}

pub use crate::ui::widgets::icon_button;

/// sRGB <-> linear (llmath.h linearTosRGB / sRGBtoLinear).
pub fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// The same value for every item, or None (mixed / empty).
pub fn same<T: PartialEq + Copy>(mut it: impl Iterator<Item = T>) -> (Option<T>, bool) {
    let Some(first) = it.next() else {
        return (None, false);
    };
    let mixed = it.any(|v| v != first);
    (Some(first), mixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_of_the_build_tools_opens_on_its_current_choice() {
        use crate::ui::widgets::choice_tests::{assert_opens_on, opened};
        let names: Vec<String> = (0..20).map(|i| format!("kind {i}")).collect();
        let items: Vec<(&str, usize)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let texts = opened("kind 17", |ui| {
            combo(ui, "kinds", Some(17), &items, 120.0, true);
        });
        assert_opens_on(&texts, "kind 17", "kind 0");
    }

    #[test]
    fn megaprim_spinner_displays_existing_size_but_clamps_typed_edits() {
        for (typed, expected) in [("32", 32.0), ("128", 64.0), ("0", 0.01)] {
            let ctx = egui::Context::default();
            let mut value = 128.125;
            let mut point = egui::Pos2::ZERO;
            let mut show = |events: Vec<egui::Event>| {
                let mut edit = Edit::default();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0))),
                        events,
                        focused: true,
                        ..Default::default()
                    },
                    |ui| {
                        point = ui.cursor().min + egui::vec2(25.0, 13.0);
                        edit = spin(ui, &mut value, 0.01, 0.01..=64.0, 3, 90.0, false);
                    },
                );
                output.textures_delta.clear();
                (value, edit, point)
            };
            let (_, _, point) = show(vec![]);
            for _ in 0..3 {
                let (value, edit, _) = show(vec![]);
                assert_eq!(value, 128.125);
                assert_eq!(edit, Edit::default());
            }
            show(vec![egui::Event::PointerMoved(point)]);
            for pressed in [true, false] {
                show(vec![egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            assert!(ctx.memory(|m| m.focused()).is_some());
            let (value, edit, _) = show(vec![egui::Event::Text(typed.into())]);
            assert_eq!(value, 128.125, "Typing must remain a draft");
            assert_eq!(edit, Edit::default());
            let (value, edit, _) = show(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]);
            assert_eq!(value, expected);
            assert!(edit.changed && edit.commit);
            let (value, edit, _) = show(vec![]);
            assert_eq!(value, expected);
            assert_eq!(edit, Edit::default(), "An edit must commit only once");
        }
    }

    #[test]
    fn increment_buttons_commit_clamp_and_inherit_disabled_state() {
        let ctx = egui::Context::default();
        let mut value = 0.95;
        let mut step_at = egui::Pos2::ZERO;
        let mut show = |events: Vec<egui::Event>, enabled| {
            let mut result = Edit::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        step_at = ui.cursor().min + egui::vec2(63.5, 6.5);
                        result = spin(ui, &mut value, 0.1, 0.0..=1.0, 3, 70.0, false);
                    });
                },
            );
            output.textures_delta.clear();
            (value, result, step_at)
        };
        let (_, _, point) = show(vec![], true);
        show(vec![egui::Event::PointerMoved(point)], true);
        for pressed in [true, false] {
            let (value, result, _) = show(
                vec![egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
                true,
            );
            if !pressed {
                assert_eq!(value, 1.0);
                assert!(result.changed && result.commit);
            }
        }
        for pressed in [true, false] {
            let (value, result, _) = show(
                vec![egui::Event::PointerButton {
                    pos: point + egui::vec2(0.0, 13.0),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
                false,
            );
            assert_eq!(value, 1.0);
            assert!(!result.changed && !result.commit);
        }
    }

    fn input(time: f64, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
            time: Some(time),
            events,
            focused: true,
            ..Default::default()
        }
    }

    fn wheel(y: f32, unit: egui::MouseWheelUnit, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers,
        }
    }

    fn button(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    struct Shown {
        edit: Edit,
        field: egui::Pos2,
        gap: egui::Pos2,
        arrow: egui::Pos2,
        offset: f32,
    }

    /// One notch up is a positive delta.y: X11 button 4, Wayland's negated
    /// discrete axis and WM_MOUSEWHEEL all report a roll away from the user
    /// that way, and that roll raises a Legacy spinner.
    #[test]
    fn wheel_over_a_spinner_steps_clamps_and_leaves_the_panel_still() {
        let ctx = egui::Context::default();
        let value = std::cell::Cell::new(0.5f32);
        let run = |time: f64, events: Vec<egui::Event>, enabled: bool| {
            let mut shown = Shown {
                edit: Edit::default(),
                field: egui::Pos2::ZERO,
                gap: egui::Pos2::ZERO,
                arrow: egui::Pos2::ZERO,
                offset: 0.0,
            };
            let mut current = value.get();
            let mut output = ctx.run_ui(input(time, events), |ui| {
                let scrolled = crate::ui::scroll_area::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                    ui.add_space(30.0);
                    shown.gap = ui.min_rect().min + egui::vec2(12.0, 8.0);
                    shown.field = ui.cursor().min + egui::vec2(20.0, 10.0);
                    ui.add_enabled_ui(enabled, |ui| {
                        shown.edit = spin(ui, &mut current, 0.1, 0.0..=1.0, 2, 90.0, false);
                    });
                    ui.add_space(400.0);
                });
                shown.offset = scrolled.state.clamped_offset().y;
            });
            output.textures_delta.clear();
            value.set(current);
            shown
        };
        let laid = run(0.0, vec![], true);
        let field = laid.field;
        let gap = laid.gap;
        let up = run(
            0.1,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            true,
        );
        assert!(
            (value.get() - 0.6).abs() < 1e-4,
            "a notch up raises by one increment, got {}",
            value.get()
        );
        assert!(up.edit.changed && up.edit.commit);
        assert_eq!(up.offset, 0.0, "the build panel must not scroll while the field is hovered");
        let mut stayed = up.offset;
        for step in 1..6 {
            stayed = run(0.1 + step as f64 * 0.05, vec![egui::Event::PointerMoved(field)], true).offset;
        }
        assert!((value.get() - 0.6).abs() < 1e-4, "smoothing after the notch must not step again");
        assert_eq!(stayed, 0.0, "queued scroll must not move the panel while the field stays hovered");

        let several = run(
            0.5,
            vec![
                egui::Event::PointerMoved(field),
                wheel(3.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            true,
        );
        assert!(
            (value.get() - 0.9).abs() < 1e-4,
            "one event can carry several notches, got {}",
            value.get()
        );
        assert!(several.edit.commit);
        let clamped = run(
            0.6,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            true,
        );
        assert!((value.get() - 1.0).abs() < 1e-4, "the step clamps, got {}", value.get());
        assert!(clamped.edit.commit);
        run(
            0.7,
            vec![
                egui::Event::PointerMoved(field),
                wheel(-1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            true,
        );
        assert!((value.get() - 0.9).abs() < 1e-4, "a notch down lowers, got {}", value.get());

        value.set(0.5);
        run(
            0.8,
            vec![
                egui::Event::PointerMoved(field),
                wheel(30.0, egui::MouseWheelUnit::Point, Default::default()),
            ],
            true,
        );
        assert!((value.get() - 0.5).abs() < 1e-4, "a short trackpad flick is not a whole notch yet");
        run(
            0.9,
            vec![
                egui::Event::PointerMoved(field),
                wheel(30.0, egui::MouseWheelUnit::Point, Default::default()),
            ],
            true,
        );
        assert!(
            (value.get() - 0.6).abs() < 1e-4,
            "points accumulate to one notch (55 points), got {}",
            value.get()
        );

        let parked = value.get();
        let mut scrolled = run(
            1.0,
            vec![
                egui::Event::PointerMoved(gap),
                wheel(-1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            true,
        );
        assert_eq!(value.get(), parked, "a wheel that is not over the field does not edit it");
        let mut moved = scrolled.offset != 0.0;
        for step in 1..8 {
            scrolled = run(1.0 + step as f64 * 0.05, vec![egui::Event::PointerMoved(gap)], true);
            moved |= scrolled.offset != 0.0;
        }
        assert!(moved, "the same wheel over the panel still scrolls it");

        let parked = value.get();
        let parked_offset = scrolled.offset;
        let mut disabled = run(
            1.5,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
            false,
        );
        assert_eq!(value.get(), parked, "a disabled field does not step");
        let mut disabled_scrolls = disabled.offset != parked_offset;
        for step in 1..8 {
            disabled = run(1.5 + step as f64 * 0.05, vec![egui::Event::PointerMoved(field)], false);
            disabled_scrolls |= disabled.offset != parked_offset;
        }
        assert!(disabled_scrolls, "a disabled field must not eat the panel's wheel");
    }

    #[test]
    fn arrow_and_wheel_modifiers_scale_the_increment() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.75);
        let value = std::cell::Cell::new(1.0f32);
        let run = |events: Vec<egui::Event>| {
            let mut shown = Shown {
                edit: Edit::default(),
                field: egui::Pos2::ZERO,
                gap: egui::Pos2::ZERO,
                arrow: egui::Pos2::ZERO,
                offset: 0.0,
            };
            let mut current = value.get();
            let mut output = ctx.run_ui(input(0.0, events), |ui| {
                shown.field = ui.cursor().min + egui::vec2(20.0, 10.0);
                shown.arrow = ui.cursor().min + egui::vec2(83.5, 6.5);
                shown.edit = spin(ui, &mut current, 0.1, 0.0..=100.0, 3, 90.0, false);
            });
            output.textures_delta.clear();
            value.set(current);
            shown
        };
        let laid = run(vec![]);
        let arrow = laid.arrow;
        let field = laid.field;
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        run(vec![egui::Event::ModifiersChanged(alt), egui::Event::PointerMoved(arrow)]);
        run(vec![button(arrow, true, alt)]);
        let edit = run(vec![button(arrow, false, alt)]);
        assert!((value.get() - 2.0).abs() < 1e-3, "Alt on an arrow is ×10, got {}", value.get());
        assert!(edit.edit.changed && edit.edit.commit);
        run(vec![egui::Event::ModifiersChanged(ctrl), egui::Event::PointerMoved(arrow)]);
        run(vec![button(arrow, true, ctrl)]);
        run(vec![button(arrow, false, ctrl)]);
        assert!((value.get() - 2.01).abs() < 1e-3, "Ctrl on an arrow is ×0.1, got {}", value.get());
        run(vec![egui::Event::ModifiersChanged(shift), egui::Event::PointerMoved(arrow)]);
        run(vec![button(arrow, true, shift)]);
        run(vec![button(arrow, false, shift)]);
        assert!(
            (value.get() - 2.011).abs() < 1e-3,
            "Shift on an arrow is ×0.01, got {}",
            value.get()
        );
        run(vec![egui::Event::ModifiersChanged(Default::default())]);
        let edit = run(vec![egui::Event::PointerMoved(field), wheel(1.0, egui::MouseWheelUnit::Line, alt)]);
        assert!((value.get() - 3.011).abs() < 1e-3, "Alt on the wheel is ×10, got {}", value.get());
        assert!(edit.edit.commit);
        run(vec![egui::Event::PointerMoved(field), wheel(1.0, egui::MouseWheelUnit::Line, ctrl)]);
        assert!((value.get() - 3.021).abs() < 1e-3, "Ctrl on the wheel is ×0.1, got {}", value.get());
    }

    /// LLSpinCtrl::onUpBtn rounds a step with clamp_precision: on a field
    /// with no decimals, Ctrl and Shift change nothing, report nothing and
    /// leave no hidden fraction; Alt still steps.
    #[test]
    fn steps_finer_than_the_field_round_away() {
        let ctx = egui::Context::default();
        let value = std::cell::Cell::new(100.0f32);
        let run = |events: Vec<egui::Event>| {
            let mut field = egui::Pos2::ZERO;
            let mut edit = Edit::default();
            let mut current = value.get();
            let mut output = ctx.run_ui(input(0.0, events), |ui| {
                field = ui.cursor().min + egui::vec2(20.0, 10.0);
                edit = spin(ui, &mut current, 1.0, 0.0..=255.0, 0, 90.0, false);
            });
            output.textures_delta.clear();
            value.set(current);
            (field, edit)
        };
        let (field, _) = run(vec![]);
        for (name, modifiers) in [
            (
                "Ctrl",
                egui::Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            (
                "Shift",
                egui::Modifiers {
                    shift: true,
                    ..Default::default()
                },
            ),
        ] {
            let (_, edit) = run(vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, modifiers),
            ]);
            assert_eq!(value.get(), 100.0, "{name} on a 0-decimal field leaves 100 at 100");
            assert!(!edit.changed && !edit.commit, "{name} reports no change");
        }
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let (_, edit) = run(vec![egui::Event::PointerMoved(field), wheel(1.0, egui::MouseWheelUnit::Line, alt)]);
        assert_eq!(value.get(), 110.0);
        assert!(edit.changed && edit.commit);
    }

    #[test]
    fn held_arrow_waits_then_repeats_until_release() {
        let ctx = egui::Context::default();
        let value = std::cell::Cell::new(0.0f32);
        let run = |time: f64, events: Vec<egui::Event>| {
            let mut arrow = egui::Pos2::ZERO;
            let mut current = value.get();
            let mut output = ctx.run_ui(input(time, events), |ui| {
                arrow = ui.cursor().min + egui::vec2(83.5, 6.5);
                let _ = spin(ui, &mut current, 0.1, 0.0..=100.0, 2, 90.0, false);
            });
            output.textures_delta.clear();
            value.set(current);
            arrow
        };
        let arrow = run(0.0, vec![]);
        run(0.0, vec![egui::Event::PointerMoved(arrow), button(arrow, true, Default::default())]);
        assert_eq!(value.get(), 0.0, "the press itself does not step; the release does");
        run(0.49, vec![egui::Event::PointerMoved(arrow)]);
        assert_eq!(value.get(), 0.0, "nothing repeats before the 0.5 s hold");
        run(0.50, vec![egui::Event::PointerMoved(arrow)]);
        assert!(
            (value.get() - 0.1).abs() < 1e-4,
            "the first repeat is at 0.5 s, got {}",
            value.get()
        );
        run(0.54, vec![egui::Event::PointerMoved(arrow)]);
        assert!((value.get() - 0.1).abs() < 1e-4, "repeats are 50 ms apart, not every frame");
        run(0.55, vec![egui::Event::PointerMoved(arrow)]);
        assert!(
            (value.get() - 0.2).abs() < 1e-4,
            "the next repeat is 50 ms later, got {}",
            value.get()
        );
        run(
            0.60,
            vec![egui::Event::PointerMoved(arrow), button(arrow, false, Default::default())],
        );
        assert!(
            (value.get() - 0.4).abs() < 1e-4,
            "release steps once more, and the repeat that came due, got {}",
            value.get()
        );
        run(1.0, vec![]);
        assert!((value.get() - 0.4).abs() < 1e-4, "it stops when the button is up");

        value.set(0.0);
        let arrow = run(2.0, vec![egui::Event::PointerMoved(arrow), button(arrow, true, Default::default())]);
        run(
            2.2,
            vec![egui::Event::PointerMoved(arrow), button(arrow, false, Default::default())],
        );
        assert!((value.get() - 0.1).abs() < 1e-4, "a short click is one step, got {}", value.get());

        // egui stops calling a press a click after 0.8 s. The release on the
        // arrow is still one step, and the repeats that came due still apply.
        value.set(0.0);
        let arrow = run(3.0, vec![egui::Event::PointerMoved(arrow), button(arrow, true, Default::default())]);
        assert_eq!(value.get(), 0.0);
        run(3.85, vec![egui::Event::PointerMoved(arrow)]);
        assert!(
            (value.get() - 0.8).abs() < 1e-4,
            "a jump past the click window still pays the repeats that came due, got {}",
            value.get()
        );
        run(
            3.90,
            vec![egui::Event::PointerMoved(arrow), button(arrow, false, Default::default())],
        );
        assert!(
            (value.get() - 1.0).abs() < 1e-4,
            "releasing after 0.8 s still steps once more, got {}",
            value.get()
        );
    }

    #[test]
    fn tab_from_one_spinner_lands_on_the_next() {
        let ctx = egui::Context::default();
        let first = std::cell::Cell::new(1.0f32);
        let second = std::cell::Cell::new(2.0f32);
        let show = |events: Vec<egui::Event>| {
            let mut field = egui::Pos2::ZERO;
            let mut a = first.get();
            let mut b = second.get();
            let mut output = ctx.run_ui(input(0.0, events), |ui| {
                field = ui.cursor().min + egui::vec2(20.0, 10.0);
                let _ = spin(ui, &mut a, 0.1, 0.0..=10.0, 2, 90.0, false);
                let _ = spin(ui, &mut b, 0.1, 0.0..=10.0, 2, 90.0, false);
            });
            output.textures_delta.clear();
            first.set(a);
            second.set(b);
            field
        };
        let field = show(vec![]);
        show(vec![egui::Event::PointerMoved(field), button(field, true, Default::default())]);
        show(vec![button(field, false, Default::default())]);
        assert!(ctx.memory(|m| m.focused()).is_some(), "clicking the field focuses it");
        show(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        // The next field is what receives the typed number. An arrow that
        // still takes Tab focus drops the keystroke and both values stay.
        show(vec![egui::Event::Text("9".into())]);
        show(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert_eq!(first.get(), 1.0, "Tab must leave the field that was just edited");
        assert_eq!(second.get(), 9.0, "Tab must skip both arrows and focus the next field");
    }

    #[test]
    fn drag_and_typed_text_ignore_the_wheel() {
        let drag_to = |with_wheel: bool| {
            let ctx = egui::Context::default();
            let value = std::cell::Cell::new(10.0f32);
            let run = |events: Vec<egui::Event>| {
                let mut field = egui::Pos2::ZERO;
                let mut current = value.get();
                let mut output = ctx.run_ui(input(0.0, events), |ui| {
                    field = ui.cursor().min + egui::vec2(20.0, 10.0);
                    let _ = spin(ui, &mut current, 1.0, 0.0..=100.0, 2, 90.0, false);
                });
                output.textures_delta.clear();
                value.set(current);
                field
            };
            let field = run(vec![]);
            run(vec![egui::Event::PointerMoved(field), button(field, true, Default::default())]);
            let mut events = vec![egui::Event::PointerMoved(field + egui::vec2(40.0, 0.0))];
            if with_wheel {
                events.push(wheel(1.0, egui::MouseWheelUnit::Line, Default::default()));
            }
            run(events);
            run(vec![button(field + egui::vec2(40.0, 0.0), false, Default::default())]);
            value.get()
        };
        let plain = drag_to(false);
        let wheeled = drag_to(true);
        assert!(plain > 10.0, "the drag still edits, got {plain}");
        assert_eq!(plain, wheeled, "a wheel during the drag must not add a step");

        let ctx = egui::Context::default();
        let value = std::cell::Cell::new(10.0f32);
        let run = |events: Vec<egui::Event>| {
            let mut field = egui::Pos2::ZERO;
            let mut edit = Edit::default();
            let mut current = value.get();
            let mut output = ctx.run_ui(input(0.0, events), |ui| {
                field = ui.cursor().min + egui::vec2(20.0, 10.0);
                edit = spin(ui, &mut current, 1.0, 0.0..=100.0, 2, 90.0, false);
            });
            output.textures_delta.clear();
            value.set(current);
            (field, edit)
        };
        let (field, _) = run(vec![]);
        run(vec![egui::Event::PointerMoved(field), button(field, true, Default::default())]);
        run(vec![button(field, false, Default::default())]);
        let (_, edit) = run(vec![egui::Event::Text("4".into())]);
        assert_eq!(value.get(), 10.0);
        assert_eq!(edit, Edit::default());
        let (_, edit) = run(vec![
            egui::Event::PointerMoved(field),
            wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
        ]);
        assert_eq!(value.get(), 10.0, "the wheel must not replace a typed draft");
        assert!(!edit.commit);
        let (_, edit) = run(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert_eq!(value.get(), 4.0, "Enter commits the typed number alone");
        assert!(edit.changed && edit.commit);
    }

    /// The build window's "wheel on hover" off (its default): the wheel over
    /// a field scrolls the panel, and steps only the field clicked into.
    #[test]
    fn without_wheel_on_hover_only_the_clicked_field_takes_the_wheel() {
        let show = |ctx: &egui::Context, value: &std::cell::Cell<f32>, time: f64, events: Vec<egui::Event>| {
            let mut field = egui::Pos2::ZERO;
            let mut edit = Edit::default();
            let mut offset = 0.0;
            let mut current = value.get();
            let mut output = ctx.run_ui(input(time, events), |ui| {
                let scrolled = crate::ui::scroll_area::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                    ui.add_space(30.0);
                    field = ui.cursor().min + egui::vec2(20.0, 10.0);
                    edit = spin(ui, &mut current, 1.0, 0.0..=100.0, 2, 90.0, false);
                    ui.add_space(400.0);
                });
                offset = scrolled.state.clamped_offset().y;
            });
            output.textures_delta.clear();
            value.set(current);
            (field, edit, offset)
        };

        let ctx = egui::Context::default();
        set_wheel_on_hover(&ctx, false);
        let value = std::cell::Cell::new(10.0f32);
        let (field, _, _) = show(&ctx, &value, 0.0, vec![]);
        let (_, edit, mut offset) = show(
            &ctx,
            &value,
            0.1,
            vec![
                egui::Event::PointerMoved(field),
                wheel(-1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
        );
        assert_eq!(value.get(), 10.0, "a field that is only hovered does not step");
        assert_eq!(edit, Edit::default());
        for step in 1..8 {
            offset = offset.max(show(&ctx, &value, 0.1 + step as f64 * 0.05, vec![egui::Event::PointerMoved(field)]).2);
        }
        assert!(offset > 0.0, "the wheel over the field scrolls the panel");

        let ctx = egui::Context::default();
        set_wheel_on_hover(&ctx, false);
        let value = std::cell::Cell::new(10.0f32);
        let (field, _, _) = show(&ctx, &value, 0.0, vec![]);
        show(
            &ctx,
            &value,
            0.0,
            vec![egui::Event::PointerMoved(field), button(field, true, Default::default())],
        );
        show(&ctx, &value, 0.0, vec![button(field, false, Default::default())]);
        let (_, edit, offset) = show(
            &ctx,
            &value,
            0.1,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
        );
        assert_eq!(value.get(), 11.0, "the field clicked into steps");
        assert!(edit.changed && edit.commit);
        assert_eq!(offset, 0.0, "and the panel stays still");
        show(&ctx, &value, 0.2, vec![egui::Event::Text("4".into())]);
        show(
            &ctx,
            &value,
            0.3,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
        );
        assert_eq!(value.get(), 11.0, "once typed in, the wheel leaves the draft alone");
        show(
            &ctx,
            &value,
            0.4,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert_eq!(value.get(), 4.0, "Enter commits the typed number");
        show(
            &ctx,
            &value,
            0.5,
            vec![
                egui::Event::PointerMoved(field),
                wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
            ],
        );
        assert_eq!(value.get(), 4.0, "after Enter the field no longer takes the wheel");
    }

    #[test]
    fn integer_spinner_rounds_modifier_steps_and_keeps_its_drag() {
        let ctx = egui::Context::default();
        let value = std::cell::Cell::new(5i32);
        let run = |events: Vec<egui::Event>| {
            let mut field = egui::Pos2::ZERO;
            let mut arrow = egui::Pos2::ZERO;
            let mut edit = Edit::default();
            let mut current = value.get();
            let mut output = ctx.run_ui(input(0.0, events), |ui| {
                field = ui.cursor().min + egui::vec2(20.0, 10.0);
                arrow = ui.cursor().min + egui::vec2(83.5, 6.5);
                edit = spin_i(ui, &mut current, 0..=100, 90.0);
            });
            output.textures_delta.clear();
            value.set(current);
            (field, arrow, edit)
        };
        let (_, arrow, _) = run(vec![]);
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        run(vec![egui::Event::ModifiersChanged(alt), egui::Event::PointerMoved(arrow)]);
        run(vec![button(arrow, true, alt)]);
        let (_, _, edit) = run(vec![button(arrow, false, alt)]);
        assert_eq!(value.get(), 15, "Alt steps an integer by 10");
        assert!(edit.commit);
        run(vec![egui::Event::ModifiersChanged(ctrl), egui::Event::PointerMoved(arrow)]);
        run(vec![button(arrow, true, ctrl)]);
        let (_, _, edit) = run(vec![button(arrow, false, ctrl)]);
        assert_eq!(value.get(), 15, "Ctrl ×0.1 rounds to no integer step");
        assert!(!edit.changed && !edit.commit);
        run(vec![egui::Event::ModifiersChanged(Default::default())]);
        let (field, _, _) = run(vec![
            egui::Event::PointerMoved(arrow),
            wheel(1.0, egui::MouseWheelUnit::Line, Default::default()),
        ]);
        let _ = field;
        assert_eq!(value.get(), 16);
        run(vec![wheel(1.0, egui::MouseWheelUnit::Line, ctrl)]);
        assert_eq!(value.get(), 16, "Ctrl on the wheel rounds to no integer step");

        let drag = |alt_drag: bool| {
            let ctx = egui::Context::default();
            let value = std::cell::Cell::new(20i32);
            let modifiers = if alt_drag { alt } else { egui::Modifiers::NONE };
            let run = |events: Vec<egui::Event>| {
                let mut field = egui::Pos2::ZERO;
                let mut current = value.get();
                let mut output = ctx.run_ui(input(0.0, events), |ui| {
                    field = ui.cursor().min + egui::vec2(20.0, 10.0);
                    let _ = spin_i(ui, &mut current, 0..=100, 90.0);
                });
                output.textures_delta.clear();
                value.set(current);
                field
            };
            let field = run(vec![]);
            run(vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(field),
                button(field, true, modifiers),
            ]);
            run(vec![egui::Event::PointerMoved(field + egui::vec2(40.0, 0.0))]);
            run(vec![button(field + egui::vec2(40.0, 0.0), false, modifiers)]);
            value.get()
        };
        assert_eq!(drag(false), drag(true), "an integer drag stays at speed 0.25, with or without Alt");
    }

    #[test]
    fn srgb_round_trip() {
        for v in [0.0, 0.01, 0.2, 0.5, 1.0] {
            assert!((linear_to_srgb(srgb_to_linear(v)) - v).abs() < 1e-5);
        }
        assert_eq!(same([1, 1, 1].into_iter()), (Some(1), false));
        assert_eq!(same([1, 2].into_iter()), (Some(1), true));
    }

    #[test]
    fn number_fields_evaluate_expressions_like_llcalc() {
        assert_eq!(parse_expression(" 12.5 "), Some(12.5));
        assert_eq!(parse_expression("1.5+0.25"), Some(1.75));
        assert_eq!(parse_expression("2*(3+1)"), Some(8.0));
        assert!((parse_expression("10/3").unwrap() - 10.0 / 3.0).abs() < 1e-5);
        assert!((parse_expression("pi").unwrap() - std::f64::consts::PI).abs() < 1e-5);
        assert_eq!(parse_expression("=4-6"), Some(-2.0));
        // A failed evaluation keeps the field's value, like evaluateFloat.
        assert_eq!(parse_expression("1+"), None);
        assert_eq!(parse_expression("abc"), None);
        assert_eq!(parse_expression("1/0"), None);
    }
}
