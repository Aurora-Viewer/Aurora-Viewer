// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llprogressview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A teleport gives the keyboard back to the world (#7277): the inventory
//! row or the web page clicked before it no longer gets the movement keys
//! once we have landed, nor does a text field left before the teleport
//! screen opened.
//!
//! The teleport screen of the reference viewers takes the keyboard from
//! whatever had it when it opens (`LLProgressView::setVisible`,
//! indra/newview/llprogressview.cpp, the same in Firestorm), and lets it go
//! once it has faded out (`LLProgressView::draw`). Aurora's screen has no
//! focus of its own: the keyboard is let go when it opens. Alchemy's own
//! teleport window (`ALFloaterProgressView::setShowProgress`,
//! indra/newview/alfloaterprogressview.cpp) opens with the focus too: it is
//! named as a comparison only, nothing here follows it.
//!
//! A teleport inside the region has no screen, and a shortcut can still give
//! the keyboard to a window under it, so the arrival lets go too of what had
//! the keyboard since. Only a text field keeps it then.
//!
//! Aurora's screen covers the windows and takes the clicks, like the
//! reference one, but not the keys, which the reference one swallows too
//! (`LLProgressView::handleKeyHere`). So words being typed when a script or
//! an accepted offer moves us keep their field, or their page: they would
//! otherwise walk the avatar and run shortcuts.

use super::App;
use crate::ui::inventory::InventoryUi;
use std::time::{Duration, Instant};

/// How long after its last letter a sentence is still being typed.
const TYPING: Duration = Duration::from_secs(5);

/// What the keyboard types in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Field(egui::Id),
    /// A web page, or media on a prim.
    Page,
}

/// The unfinished sentence: where its last letter went, and when. Enter
/// ends it, as it sends the message or goes to the address.
#[derive(Default)]
pub(crate) struct Typing {
    last: Option<(Target, Instant)>,
}

impl Typing {
    /// The events of the coming frame, for the text field with the focus.
    pub(super) fn events(&mut self, ctx: &egui::Context, events: &[egui::Event], now: Instant) {
        if !ctx.text_edit_focused() {
            return;
        }
        let Some(field) = ctx.memory(|m| m.focused()) else {
            return;
        };
        for event in events {
            if super::typing_pointer::inserts_text(event) {
                self.last = Some((Target::Field(field), now));
            } else if matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if !modifiers.shift) {
                self.last = None;
            }
        }
    }

    /// The text of a key pressed in a web page or in media on a prim.
    pub(super) fn page_key(&mut self, text: Option<&str>, now: Instant) {
        match text {
            Some("\r" | "\n") => self.last = None,
            Some(t) if !t.is_empty() && !t.chars().any(char::is_control) => self.last = Some((Target::Page, now)),
            _ => {}
        }
    }

    /// Whether `target`, which has the keyboard, is being typed in.
    fn in_progress(&self, target: Option<Target>, now: Instant) -> bool {
        self.last
            .is_some_and(|(last, at)| Some(last) == target && now.saturating_duration_since(at) < TYPING)
    }
}

/// When a teleport takes the keyboard from the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moment {
    /// The teleport screen opens.
    Leaving,
    /// The region we land in has confirmed the arrival.
    Landing,
}

/// Whether the interface lets the keyboard go at `moment`: not in the middle
/// of a sentence (`typing`), nor from a text field on landing.
fn lets_go(ctx: &egui::Context, moment: Moment, typing: bool) -> bool {
    !typing && (moment == Moment::Leaving || !ctx.text_edit_focused())
}

/// The focused widget lets the keyboard go, and no inventory list takes it
/// back, in the left pane or the right one (`panes`). Returns whether the
/// keyboard is the world's.
pub(crate) fn release(ctx: &egui::Context, panes: [&mut InventoryUi; 2], moment: Moment, typing: bool) -> bool {
    let free = lets_go(ctx, moment, typing);
    if free {
        for pane in panes {
            pane.release_world_drag_focus(ctx);
        }
    }
    free
}

impl App {
    /// The keyboard goes back to the world at the end of the frame. A
    /// departure and an arrival drained together count as the departure.
    pub(super) fn release_keyboard_for_teleport(&mut self, moment: Moment) {
        if self.teleport_keyboard_due != Some(Moment::Leaving) {
            self.teleport_keyboard_due = Some(moment);
        }
    }

    /// After the interface's pass: the keyboard asked for goes back to the
    /// world, from a web page or media on a prim too. An open dialog keeps
    /// it until its question is answered; after the pass, the one that has
    /// just confirmed the teleport no longer counts as open.
    pub(super) fn release_teleport_keyboard(&mut self) {
        if !self.in_world() {
            self.teleport_keyboard_due = None;
        }
        if self.teleport_keyboard_due.is_none() || self.egui_ctx.memory(|m| m.top_modal_layer()).is_some() {
            return;
        }
        let Some(moment) = self.teleport_keyboard_due.take() else {
            return;
        };
        let target = if self.web_has_focus() || self.media.focus.is_some() {
            Some(Target::Page)
        } else {
            self.egui_ctx.memory(|m| m.focused()).map(Target::Field)
        };
        let typing = self.teleport_typing.in_progress(target, Instant::now());
        let panes = [&mut self.inventory_ui, &mut self.dual_inventory_ui];
        if !release(&self.egui_ctx, panes, moment, typing) {
            return;
        }
        if moment == Moment::Leaving {
            // (a focus the chat asked for and has not taken yet)
            self.chat_ui.let_keyboard_go();
        }
        if let Some(web) = self.focused_web() {
            web.release_keyboard();
        }
        self.media.unfocus();
        if target.is_some() {
            log::info!("teleport: the keyboard goes back to the world ({moment:?})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Id, RawInput};

    /// No inventory list on screen.
    fn release_with_no_list(ctx: &Context, moment: Moment, typing: bool) -> bool {
        let panes = [&mut InventoryUi::default(), &mut InventoryUi::dual_pane()];
        release(ctx, panes, moment, typing)
    }

    /// One frame with a button and a field. `focus` takes the keyboard: the
    /// field with its id, the button with any other.
    fn frame(ctx: &Context, modal: bool, focus: Option<Id>) {
        crate::ui::login::test_output(ctx.run_ui(RawInput::default(), |ui| {
            if modal {
                egui::Modal::new(Id::unique("tp_modal")).show(ui.ctx(), |ui| ui.label("?"));
            }
            let button = ui.button("row");
            let field = ui.add(egui::TextEdit::singleline(&mut String::new()).id(field()));
            match focus {
                Some(id) if id == field.id => field.request_focus(),
                Some(_) => button.request_focus(),
                None => {}
            }
        }));
    }

    fn field() -> Id {
        Id::unique("tp_field")
    }

    /// Whether a teleport's `moment` frees the keyboard a widget holds.
    fn freed(focus: Id, moment: Moment) -> bool {
        let ctx = Context::default();
        for _ in 0..2 {
            frame(&ctx, false, Some(focus));
        }
        assert!(ctx.egui_wants_keyboard_input());
        release_with_no_list(&ctx, moment, false);
        !ctx.egui_wants_keyboard_input()
    }

    #[test]
    fn a_teleport_frees_the_keyboard_but_landing_leaves_a_text_field_alone() {
        let row = Id::unique("not the field");
        assert!(freed(row, Moment::Leaving));
        assert!(freed(row, Moment::Landing));
        assert!(freed(field(), Moment::Leaving));
        assert!(!freed(field(), Moment::Landing), "the words typed would walk the avatar");
    }

    /// `release_teleport_keyboard` relies on it: after a pass, a dialog
    /// counts as open only if that pass drew it.
    #[test]
    fn a_dialog_answered_in_a_pass_is_closed_after_it() {
        let ctx = Context::default();
        let open = |ctx: &Context| ctx.memory(|m| m.top_modal_layer()).is_some();
        frame(&ctx, true, None);
        assert!(open(&ctx));
        frame(&ctx, false, None);
        assert!(!open(&ctx));
    }

    fn enter() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_sentence_being_typed_keeps_its_field_until_enter_or_a_pause() {
        let ctx = Context::default();
        for _ in 0..2 {
            frame(&ctx, false, Some(field()));
        }
        let now = Instant::now();
        let target = Some(Target::Field(field()));
        let letter = egui::Event::Text("f".into());
        let mut typing = Typing::default();
        assert!(!typing.in_progress(target, now), "a field only clicked is not being typed in");
        typing.events(&ctx, std::slice::from_ref(&letter), now);
        assert!(typing.in_progress(target, now));
        assert!(!release_with_no_list(&ctx, Moment::Leaving, true));
        assert!(ctx.egui_wants_keyboard_input(), "F would fly in the middle of the sentence");
        // the row clicked after the search field was typed in
        assert!(!typing.in_progress(Some(Target::Field(Id::unique("row"))), now));
        assert!(!typing.in_progress(Some(Target::Page), now));
        assert!(!typing.in_progress(target, now + TYPING));
        typing.events(&ctx, &[letter, enter()], now);
        assert!(!typing.in_progress(target, now), "the message is sent");
    }

    #[test]
    fn a_page_is_typed_in_like_a_field() {
        let now = Instant::now();
        let mut typing = Typing::default();
        typing.page_key(None, now);
        typing.page_key(Some("\u{8}"), now);
        assert!(!typing.in_progress(Some(Target::Page), now));
        typing.page_key(Some("w"), now);
        assert!(typing.in_progress(Some(Target::Page), now));
        assert!(!typing.in_progress(None, now));
        typing.page_key(Some("\r"), now);
        assert!(!typing.in_progress(Some(Target::Page), now));
    }
}
