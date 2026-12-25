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
//! row, the chat field or the web page clicked before it no longer gets the
//! movement keys once we have landed.
//!
//! The teleport screen of the reference viewers takes the keyboard from
//! whatever had it when it opens (`LLProgressView::setVisible`,
//! indra/newview/llprogressview.cpp, the same in Firestorm; Alchemy's own
//! window is opened with the focus too), and lets it go once it has faded
//! out (`LLProgressView::draw`). Aurora's screen has no focus of its own:
//! the keyboard is let go when it opens.
//!
//! The interface stays in use behind it, and a teleport inside the region
//! has no screen, so the arrival lets go too of what had the keyboard since.
//! Only a text field keeps it then: its words would otherwise walk the
//! avatar and run shortcuts.

use super::App;
use crate::ui::inventory::InventoryUi;

/// When a teleport takes the keyboard from the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moment {
    /// The teleport screen opens.
    Leaving,
    /// The region we land in has confirmed the arrival.
    Landing,
}

/// Whether the interface lets the keyboard go at `moment`. An open dialog
/// keeps it: its question still waits for an answer.
fn lets_go(ctx: &egui::Context, moment: Moment) -> bool {
    ctx.memory(|m| m.top_modal_layer()).is_none() && (moment == Moment::Leaving || !ctx.text_edit_focused())
}

/// The focused widget lets the keyboard go, and no inventory list takes it
/// back. Returns whether the keyboard is the world's.
pub(crate) fn release(ctx: &egui::Context, inventory: &mut InventoryUi, moment: Moment) -> bool {
    let free = lets_go(ctx, moment);
    if free {
        inventory.release_world_drag_focus(ctx);
    }
    free
}

impl App {
    /// The keyboard goes back to the world, from a web page or media on a
    /// prim too.
    pub(super) fn release_keyboard_for_teleport(&mut self, moment: Moment) {
        let held = self.egui_ctx.egui_wants_keyboard_input() || self.web_has_focus() || self.media.focus.is_some();
        if !release(&self.egui_ctx, &mut self.inventory_ui, moment) {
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
        if held {
            log::info!("teleport: the keyboard goes back to the world ({moment:?})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Id, RawInput};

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
        release(&ctx, &mut InventoryUi::default(), moment);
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

    #[test]
    fn an_open_dialog_keeps_the_keyboard() {
        let ctx = Context::default();
        assert!(lets_go(&ctx, Moment::Landing));
        for _ in 0..2 {
            frame(&ctx, true, None);
        }
        assert!(!lets_go(&ctx, Moment::Leaving));
        assert!(!lets_go(&ctx, Moment::Landing));
    }
}
