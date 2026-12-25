// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llpanel.cpp, llui/llpanel.h, newview/lltoastalertpanel.cpp,
//   newview/lltoastalertpanel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The keyboard of the modal dialogs: Enter clicks the dialog's main button,
//! and its first text field takes the focus, its text selected, when the
//! dialog opens.
//!
//! Follows `LLPanel::handleKeyHere` (indra/llui/llpanel.cpp): Return with no
//! modifier commits the default button, unless the focused widget keeps it
//! (a focused button clicks itself, a multi-line editor writes a new line);
//! and `LLToastAlertPanel` (indra/newview/lltoastalertpanel.cpp): the line
//! editor of an alert gets the focus with its text selected. The default
//! button of the Legacy Viewer's alerts is their affirmative answer
//! (`default="true"`, index 0 of `okcancelbuttons`), here the `Primary`
//! button, or the `Danger` one of a dialog with no `Primary`.
//!
//! The buttons are drawn before the dialog knows what Enter did (a
//! single-line field gives up its focus on Enter, a multi-line one keeps
//! it), so the click lands on the next pass. A dialog that handles Enter
//! itself consumes it (`widgets::enter_pressed`) and gets no second click.
//!
//! A dialog that opens by itself (`Modal::unasked`: an update that is ready)
//! can come between the last letters of a chat line and its Enter. It takes no
//! answer from Enter nor Space for its first half second, the
//! `DEFAULT_BUTTON_DELAY` of `LLToastAlertPanel`. The dialogs the user opens
//! have no such wait, unlike there: Delete then Enter, typed quickly, answers.

use egui::{Context, Id, Key, LayerId};

/// Seconds before a dialog that opened by itself answers to the keyboard
/// (`DEFAULT_BUTTON_DELAY`, indra/newview/lltoastalertpanel.cpp).
const ANSWER_DELAY: f64 = 0.5;

/// What `Modal::show` keeps of a dialog between passes.
#[derive(Clone, Copy, Default)]
struct State {
    /// The pass the dialog was last shown on.
    last_pass: u64,
    /// When it opened (`InputState::time`).
    opened: f64,
    /// No answer from the keyboard yet: `ANSWER_DELAY` is not over, or a key
    /// pressed before its end is still down.
    deaf: bool,
    /// The first text field still has to take the focus.
    focus_pending: bool,
    /// The button Enter clicks, and the pass it clicks it on.
    click: Option<(Id, u64)>,
}

/// The dialog being drawn, for the buttons inside it.
#[derive(Clone, Copy)]
struct Current {
    layer: LayerId,
    primary: Option<Id>,
    danger: Option<Id>,
    click: Option<Id>,
}

fn state_id(id: Id) -> Id {
    id.with("aurora_modal_keys")
}

fn current_id() -> Id {
    Id::unique("aurora_modal_keys_current")
}

/// Kept by `begin` for `end`.
pub(super) struct Scope {
    id: Id,
    layer: LayerId,
    state: State,
    /// Enter pressed while this dialog was the top one.
    enter: bool,
    /// The widget focused before the dialog's body.
    focused: Option<Id>,
    outer: Option<Current>,
}

/// A fresh press of Enter with no modifier: Enter held down since the
/// dialog opened (on the list that opened it) does not answer it.
fn plain_enter(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none()))
    })
}

fn layer_of(ctx: &Context, id: Id) -> Option<LayerId> {
    ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get(id)
            .or_else(|| v.prev_pass.widgets.get(id))
            .map(|w| w.layer_id)
    })
}

fn is_text_field(ctx: &Context, id: Id) -> bool {
    egui::TextEdit::load_state(ctx, id).is_some()
}

/// A plain default button is the Enter target until a widget inside the
/// modal takes the keyboard. Fieldless confirmations also use this rule to
/// focus that button, matching LLToastAlertPanel's default-option focus.
pub(super) fn show_default_hint(ui: &egui::Ui) -> bool {
    ui.is_enabled()
        && ui.ctx().data(|d| {
            d.get_temp::<Current>(current_id())
                .is_some_and(|c| c.layer == ui.layer_id() && c.primary.is_none())
        })
        && ui
            .memory(|m| m.focused())
            .is_none_or(|id| layer_of(ui.ctx(), id) != Some(ui.layer_id()))
}

/// Before the dialog's body.
pub(super) fn begin(ctx: &Context, layer: LayerId, unasked: bool) -> Scope {
    let id = layer.id;
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let mut state: State = ctx.data(|d| d.get_temp(state_id(id))).unwrap_or_default();
    if state.last_pass == 0 || state.last_pass + 1 < pass {
        // opening: not shown on the previous pass
        state = State {
            opened: ctx.input(|i| i.time),
            deaf: unasked,
            focus_pending: true,
            ..State::default()
        };
    }
    state.last_pass = pass;
    let click = state.click.take().filter(|&(_, at)| at == pass).map(|(button, _)| button);
    // the top modal of the previous pass: the Enter that opened the dialog
    // does not answer it
    let top = ctx.memory(|m| m.top_modal_layer()) == Some(layer);
    let focused = ctx.memory(|m| m.focused());
    if state.deaf {
        let still_down = |i: &egui::InputState, asked: Key| {
            i.key_down(asked)
                && !i
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { key, pressed: true, repeat: false, .. } if *key == asked))
        };
        state.deaf = ctx.input(|i| i.time - state.opened < ANSWER_DELAY || still_down(i, Key::Enter) || still_down(i, Key::Space));
    }
    // the button the dialog gave the focus to would click itself; a widget
    // behind that still has it keeps its key
    if state.deaf && top && focused.is_none_or(|f| layer_of(ctx, f) == Some(layer)) {
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key {
                        key: Key::Enter | Key::Space,
                        pressed: true,
                        ..
                    }
                )
            });
        });
    }
    let current = Current {
        layer,
        primary: None,
        danger: None,
        click,
    };
    let outer = ctx.data_mut(|d| {
        let outer = d.get_temp(current_id());
        d.insert_temp(current_id(), current);
        outer
    });
    Scope {
        id,
        layer,
        state,
        enter: top && !state.deaf && plain_enter(ctx),
        focused,
        outer,
    }
}

/// After the dialog's body.
pub(super) fn end(ctx: &Context, scope: Scope) {
    let Scope {
        id,
        layer,
        mut state,
        enter,
        focused,
        outer,
    } = scope;
    let current: Option<Current> = ctx.data_mut(|d| {
        let current = d.get_temp(current_id());
        match outer {
            Some(outer) => {
                d.insert_temp(current_id(), outer);
            }
            None => d.remove::<Current>(current_id()),
        }
        current
    });
    let focused_now = ctx.memory(|m| m.focused());
    let inside = |id: Id| layer_of(ctx, id) == Some(layer);
    if state.focus_pending {
        focus_first_field(ctx, layer, focused_now.filter(|&f| inside(f)), &mut state);
    }
    // still there: nothing in the dialog took it
    if enter && plain_enter(ctx) {
        let answers = match focused.filter(|&f| inside(f)) {
            None => true,
            // a single-line field gives up its focus on Enter
            Some(field) => is_text_field(ctx, field) && focused_now != Some(field),
        };
        if let Some(button) = current.and_then(|c| c.primary.or(c.danger)).filter(|_| answers) {
            let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
            state.click = Some((button, pass + 1));
            ctx.request_repaint();
        }
    }
    ctx.data_mut(|d| d.insert_temp(state_id(id), state));
}

/// The first enabled text field of the dialog takes the focus, its text
/// selected; a dialog with no field takes it away from the widgets behind.
/// The first pass of an area only measures it, its widgets disabled: wait
/// for one that can be used.
fn focus_first_field(ctx: &Context, layer: LayerId, focused: Option<Id>, state: &mut State) {
    if focused.is_some() {
        // the dialog chose its own
        state.focus_pending = false;
        return;
    }
    let usable: Vec<(Id, bool)> = ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(layer)
            .filter(|w| w.enabled && w.sense.is_focusable())
            .map(|w| (w.id, w.sense.senses_drag()))
            .collect()
    });
    if usable.is_empty() {
        return;
    }
    // in the order they were laid out
    let field = usable
        .into_iter()
        .find(|&(id, drag)| drag && is_text_field(ctx, id))
        .map(|(id, _)| id);
    state.focus_pending = false;
    match field {
        Some(field) => {
            ctx.memory_mut(|m| m.request_focus(field));
            if let Some(mut text) = egui::TextEdit::load_state(ctx, field) {
                // clamped to the text by the field
                text.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(usize::MAX),
                )));
                text.store(ctx, field);
            }
        }
        None => {
            if ctx.memory(|m| m.focused()).is_some() {
                ctx.memory_mut(|m| m.stop_text_input());
            }
        }
    }
}

/// Which answer of the dialog a button gives.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Primary,
    Danger,
}

/// An `answer` button of a dialog: the first enabled one of its kind is the
/// one Enter clicks.
pub(crate) fn offer(response: &mut egui::Response, answer: Answer) {
    // a greyed `action_button_if` stays in an enabled Ui, sensing hover only
    if !response.enabled() || !response.sense.senses_click() {
        return;
    }
    let (id, layer) = (response.id, response.layer_id);
    let clicked = response.ctx.data_mut(|d| {
        let Some(mut current) = d.get_temp::<Current>(current_id()).filter(|c| c.layer == layer) else {
            return false;
        };
        let slot = match answer {
            Answer::Primary => &mut current.primary,
            Answer::Danger => &mut current.danger,
        };
        slot.get_or_insert(id);
        d.insert_temp(current_id(), current);
        current.click == Some(id)
    });
    if clicked {
        response.flags.insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
    }
}

/// The main answer of a dialog drawn with a plain button: Enter clicks it,
/// as it clicks a `Primary` one.
pub(crate) fn default_button(mut response: egui::Response) -> egui::Response {
    offer(&mut response, Answer::Primary);
    response
}

/// Enter with no modifier, consumed: for a dialog that does something of its
/// own with it (search, a field's commit), so Enter does not click its main
/// button too.
pub(crate) fn enter_pressed(ui: &egui::Ui) -> bool {
    ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, Key::Enter))
}

#[cfg(test)]
mod tests {
    use crate::ui::widgets::{self, ActionKind, Modal};
    use egui::{Event, Id, Key, Modifiers};

    #[derive(Clone, Copy, PartialEq)]
    enum Field {
        None,
        Single,
        Multi,
    }

    struct Dialog {
        field: Field,
        /// A `Primary` answer, else a `Danger` one.
        primary: bool,
        /// The dialog commits its field on Enter itself.
        own_enter: bool,
        /// The main button can be clicked.
        main_enabled: bool,
        text: String,
    }

    #[derive(Default)]
    struct Pass {
        main: bool,
        cancel: Option<egui::Response>,
        field: Option<Id>,
        own: bool,
    }

    fn enter() -> Event {
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn pass(ctx: &egui::Context, d: &mut Dialog, events: Vec<Event>) -> Pass {
        let p = crate::theme::Theme::default().palette();
        let mut out = Pass::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events,
            ..Default::default()
        };
        let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            Modal::new(Id::unique("modal_keys_test")).show(ui.ctx(), |ui| {
                ui.label("Question");
                out.field = match d.field {
                    Field::None => None,
                    Field::Single => Some(ui.add(egui::TextEdit::singleline(&mut d.text)).id),
                    Field::Multi => Some(ui.add(egui::TextEdit::multiline(&mut d.text)).id),
                };
                if d.own_enter {
                    out.own = widgets::enter_pressed(ui);
                }
                ui.horizontal(|ui| {
                    let size = egui::vec2(0.0, 26.0);
                    out.cancel = Some(widgets::action_button(ui, &p, "x", "Cancel", ActionKind::Flat, size));
                    let kind = if d.primary { ActionKind::Primary } else { ActionKind::Danger };
                    out.main = widgets::action_button_if(ui, &p, "check", "OK", kind, size, d.main_enabled).clicked();
                });
            });
        }));
        out
    }

    fn opened(field: Field) -> (egui::Context, Dialog) {
        let ctx = egui::Context::default();
        let mut d = Dialog {
            field,
            primary: true,
            own_enter: false,
            main_enabled: true,
            text: "Outfit".into(),
        };
        for _ in 0..3 {
            assert!(!pass(&ctx, &mut d, vec![]).main);
        }
        (ctx, d)
    }

    #[test]
    fn the_first_field_takes_the_focus_with_its_text_selected() {
        let (ctx, mut d) = opened(Field::Single);
        let field = pass(&ctx, &mut d, vec![]).field.expect("field");
        assert_eq!(ctx.memory(|m| m.focused()), Some(field));
        let range = egui::TextEdit::load_state(&ctx, field)
            .and_then(|s| s.cursor.char_range())
            .expect("selection");
        let ends = [range.primary.index, range.secondary.index].map(|i| i.0);
        assert_eq!((ends[0].min(ends[1]), ends[0].max(ends[1])), (0, d.text.chars().count()));
    }

    #[test]
    fn enter_in_a_single_line_field_clicks_the_main_button_once() {
        let (ctx, mut d) = opened(Field::Single);
        assert!(!pass(&ctx, &mut d, vec![enter()]).main);
        assert!(pass(&ctx, &mut d, vec![]).main, "clicked on the next pass");
        assert!(!pass(&ctx, &mut d, vec![]).main, "only once");
        assert_eq!(d.text, "Outfit");
    }

    #[test]
    fn the_enter_that_opens_a_dialog_does_not_answer_it() {
        let ctx = egui::Context::default();
        let mut d = Dialog {
            field: Field::None,
            primary: true,
            own_enter: false,
            main_enabled: true,
            text: String::new(),
        };
        assert!(!pass(&ctx, &mut d, vec![enter()]).main);
        for _ in 0..3 {
            assert!(!pass(&ctx, &mut d, vec![]).main);
        }
    }

    /// The last letters of a chat line, and its Enter, as a dialog opens by
    /// itself: its default button has the focus and would click itself.
    #[test]
    fn a_dialog_that_opened_by_itself_takes_no_answer_at_first() {
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let p = crate::theme::Theme::default().palette();
        for asked in [Key::Enter, Key::Space] {
            let ctx = egui::Context::default();
            let show = |time: f64, events: Vec<Event>| {
                let mut answered = false;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    Modal::new(Id::unique("just_opened")).unasked().show(ui.ctx(), |ui| {
                        answered |= widgets::default_button_sized(ui, &p, "Restart", egui::vec2(120.0, 28.0)).clicked();
                    });
                }));
                answered
            };
            for time in [0.0, 0.05, 0.1] {
                assert!(!show(time, vec![]));
            }
            assert!(!show(0.2, vec![key(asked, true)]), "{asked:?} pressed too early");
            // held past the delay: still the key of the chat line
            for time in [0.4, 0.6, 0.8] {
                assert!(!show(time, vec![key(asked, true)]), "{asked:?} held at {time}");
            }
            assert!(!show(0.9, vec![key(asked, false)]));
            let answered = show(1.0, vec![key(asked, true)]) | show(1.1, vec![]);
            assert!(answered, "{asked:?} pressed once the dialog was read");
        }
    }

    #[test]
    fn a_greyed_main_button_is_not_clicked() {
        let (ctx, mut d) = opened(Field::Single);
        d.main_enabled = false;
        pass(&ctx, &mut d, vec![]);
        pass(&ctx, &mut d, vec![enter()]);
        assert!(!pass(&ctx, &mut d, vec![]).main);
    }

    #[test]
    fn an_enter_held_since_the_dialog_opened_does_not_answer_it() {
        let ctx = egui::Context::default();
        let mut d = Dialog {
            field: Field::None,
            primary: true,
            own_enter: false,
            main_enabled: true,
            text: String::new(),
        };
        // the press that opened it, then the key repeats (egui marks a press
        // of a key still down as a repeat)
        assert!(!pass(&ctx, &mut d, vec![enter()]).main);
        for _ in 0..4 {
            assert!(!pass(&ctx, &mut d, vec![enter()]).main);
        }
    }

    #[test]
    fn a_multi_line_field_keeps_enter_for_a_new_line() {
        let (ctx, mut d) = opened(Field::Multi);
        pass(&ctx, &mut d, vec![enter()]);
        for _ in 0..3 {
            assert!(!pass(&ctx, &mut d, vec![]).main);
        }
        assert!(d.text.contains('\n'));
    }

    #[test]
    fn without_a_primary_button_enter_clicks_the_danger_one() {
        let ctx = egui::Context::default();
        let mut d = Dialog {
            field: Field::None,
            primary: false,
            own_enter: false,
            main_enabled: true,
            text: String::new(),
        };
        for _ in 0..3 {
            pass(&ctx, &mut d, vec![]);
        }
        assert!(!pass(&ctx, &mut d, vec![enter()]).main);
        assert!(pass(&ctx, &mut d, vec![]).main);
    }

    #[test]
    fn a_focused_button_answers_enter_alone() {
        let (ctx, mut d) = opened(Field::None);
        let cancel = pass(&ctx, &mut d, vec![]).cancel.expect("cancel").id;
        ctx.memory_mut(|m| m.request_focus(cancel));
        pass(&ctx, &mut d, vec![]);
        let answer = pass(&ctx, &mut d, vec![enter()]);
        assert!(answer.cancel.expect("cancel").clicked(), "egui clicks the focused button");
        assert!(!answer.main);
        assert!(!pass(&ctx, &mut d, vec![]).main);
    }

    #[test]
    fn a_confirmation_default_does_not_take_focus_from_a_modal_above_it() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let field = Id::unique("upper_modal_text");
        let mut text = String::new();
        for frame in 0..7 {
            let _ = crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    events: if frame == 6 { vec![Event::Text("kept".into())] } else { Vec::new() },
                    ..Default::default()
                },
                |ui| {
                    Modal::new(Id::unique("lower_confirmation")).show(ui.ctx(), |ui| {
                        widgets::default_button_sized(ui, &p, "Delete", egui::vec2(120.0, 28.0));
                    });
                    if frame >= 3 {
                        Modal::new(Id::unique("upper_modal")).show(ui.ctx(), |ui| {
                            ui.add(egui::TextEdit::singleline(&mut text).id(field));
                        });
                    }
                },
            ));
            if frame >= 4 {
                assert!(ctx.memory(|m| m.has_focus(field)), "the upper modal retains its keyboard");
            }
        }
        assert_eq!(text, "kept", "typing stays in the upper modal");
    }

    #[test]
    fn a_dialog_that_takes_enter_itself_gets_no_second_click() {
        let (ctx, mut d) = opened(Field::Single);
        d.own_enter = true;
        assert!(pass(&ctx, &mut d, vec![enter()]).own);
        for _ in 0..3 {
            assert!(!pass(&ctx, &mut d, vec![]).main);
        }
    }
}
