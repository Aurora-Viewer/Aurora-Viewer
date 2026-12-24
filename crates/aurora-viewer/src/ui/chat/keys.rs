// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llfloaterimcontainer.cpp, newview/llfloaterimcontainer.h,
//   llui/llmultifloater.cpp, llui/llmultifloater.h, llui/lltabcontainer.cpp,
//   llui/lltabcontainer.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The keyboard of the Conversations window's tabs (#651).
//!
//! Next conversation shows the conversation below in the list, Previous
//! conversation the one above, round the list, while the keyboard is in
//! the window. Their keys are the user's (`shortcuts.rs`): Ctrl + Tab and
//! Alt + Down, Ctrl + Shift + Tab and Alt + Up by default, as in the
//! Legacy Viewer (LLFloaterIMContainer::handleKeyHere,
//! indra/newview/llfloaterimcontainer.cpp; LLTabContainer::handleKeyHere
//! and selectNextTab, which goes round, indra/llui/lltabcontainer.cpp,
//! originally LGPL 2.1). Its Alt + Left / Right no longer cycle: a shortcut
//! holds two keys (human choice of 2026-11-15), and they stay the field's
//! (Option + Left / Right move by word on macOS). Its field takes the
//! keyboard, so the next press goes on; elsewhere these keys stay the
//! camera's. Contacts is not a conversation and is left out.
//!
//! Ctrl+W, the window being the frontmost (`close_key`), closes the
//! conversation shown, and the window itself when that tab cannot be closed
//! (the nearby chat, Contacts) or the window is minimized
//! (LLMultiFloater::closeDockedFloater, indra/llui/llmultifloater.cpp). The
//! conversation shown next is the one below the closed one, or above it at
//! the end of the list (LLTabContainer::removeTabPanel): pressed again, it
//! closes the conversations one after the other, then the window.
//! Ctrl+Shift+W closes the window with the others (Close All Windows),
//! not one conversation.

use super::{ChatUi, ConvAction};
use crate::world::World;
use uuid::Uuid;

/// The Conversations floater's id.
const WINDOW: &str = "conversations";

/// A conversation of the list (None: the nearby chat).
pub(super) type Tab = Option<Uuid>;

/// The conversation one step from `current` in `order`, round the list;
/// from none of them (Contacts shown) the first or the last. None when
/// there is no other.
pub(super) fn step(order: &[Tab], current: Option<Tab>, forward: bool) -> Option<Tab> {
    let n = order.len();
    let at = current.and_then(|c| order.iter().position(|t| *t == c));
    let to = match at {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n.checked_sub(1)?,
    };
    order.get(to).copied().filter(|t| Some(*t) != current)
}

/// What shows once `closed` is closed: the conversation below it in
/// `order`, else the one above, else the nearby chat.
pub(super) fn after_close(order: &[Tab], closed: Uuid) -> Tab {
    let i = order.iter().position(|t| *t == Some(closed))?;
    order
        .get(i + 1)
        .or_else(|| i.checked_sub(1).and_then(|i| order.get(i)))
        .copied()
        .flatten()
}

/// Whether a pressed key cycles the conversations, and which way: `true`
/// goes to the one below in the list, `false` to the one above.
pub(super) fn cycle(
    keys: &super::shortcuts::ChatKeys,
    key: egui::Key,
    physical: Option<egui::Key>,
    modifiers: egui::Modifiers,
) -> Option<bool> {
    use crate::keybinds::Action;
    if keys.hit(Action::ChatNextConversation, key, physical, modifiers) {
        Some(true)
    } else if keys.hit(Action::ChatPreviousConversation, key, physical, modifiers) {
        Some(false)
    } else {
        None
    }
}

/// The keys of this frame, before the window's field reads them. `order`:
/// the conversations as the list shows them.
pub(super) fn handle(ctx: &egui::Context, st: &mut ChatUi, order: &[Tab], actions: &mut Vec<ConvAction>) {
    let current = (!st.contacts).then_some(st.selected);
    let window = egui::Id::unique(WINDOW);
    // the cross of the window otherwise (`widgets::Floater`)
    if !crate::ui::close_key::closes_every_window(ctx)
        && let Some(Some(closed)) = current
        && !crate::ui::widgets::floater_minimized(ctx, WINDOW)
        && crate::ui::close_key::take(ctx, window)
    {
        let next = after_close(order, closed);
        st.select_after_close(next);
        st.reveal = next;
        actions.push(ConvAction::Close(closed));
        return;
    }
    let layer = egui::LayerId::new(egui::Order::Middle, window);
    let in_window = ctx
        .memory(|m| m.focused())
        .and_then(|field| ctx.read_response(field))
        .is_some_and(|field| field.layer_id == layer);
    if !in_window {
        return;
    }
    // (held down, each repeat goes one further, as in a list)
    let keys = super::shortcuts::get(ctx);
    let mut forward = None;
    ctx.input_mut(|i| {
        i.events.retain(|event| {
            if let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = event
                && let Some(next) = cycle(&keys, *key, *physical_key, *modifiers)
            {
                forward.get_or_insert(next);
                false
            } else {
                true
            }
        });
    });
    if let Some(tab) = forward.and_then(|forward| step(order, current, forward)) {
        st.select_tab(tab);
        st.reveal = tab;
    }
}

/// The conversations of the Legacy style's list, from top to bottom.
pub(super) fn legacy_order(world: &World, st: &ChatUi) -> Vec<Tab> {
    std::iter::once(None)
        .chain(st.reorder.sessions(world).into_iter().map(|(id, _)| Some(id)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const C: Uuid = Uuid::from_u128(3);

    #[test]
    fn the_cycling_keys_are_ctrl_tab_and_alt_up_down() {
        use egui::Modifiers;
        let keys = super::super::shortcuts::ChatKeys::of(&crate::keybinds::KeyBindings::default());
        let cycle = |key, modifiers| cycle(&keys, key, None, modifiers);
        let ctrl = Modifiers::CTRL;
        let ctrl_shift = ctrl | Modifiers::SHIFT;
        let alt = Modifiers::ALT;
        // a real Command press on macOS
        let cmd = Modifiers {
            mac_cmd: true,
            command: true,
            ..Modifiers::NONE
        };
        // Physical Control on macOS reaches egui as Ctrl + Command.
        let mac_ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        assert_eq!(cycle(egui::Key::Tab, ctrl), Some(true));
        assert_eq!(cycle(egui::Key::Tab, ctrl_shift), Some(false));
        assert_eq!(cycle(egui::Key::Tab, mac_ctrl), Some(true));
        // Command is the Legacy Viewer's MASK_CONTROL there: Command+Tab is
        // Ctrl+Tab (macOS takes it first for its app switcher)
        assert_eq!(cycle(egui::Key::Tab, cmd), Some(true));
        assert_eq!(cycle(egui::Key::ArrowUp, alt), Some(false));
        assert_eq!(cycle(egui::Key::ArrowDown, alt), Some(true));
        // Alt+Left / Right stay the field's (two keys per shortcut)
        assert_eq!(cycle(egui::Key::ArrowLeft, alt), None);
        assert_eq!(cycle(egui::Key::ArrowRight, alt), None);
        assert_eq!(cycle(egui::Key::ArrowUp, alt | Modifiers::SHIFT), None);
        assert_eq!(cycle(egui::Key::ArrowUp, alt | ctrl), None);
        assert_eq!(cycle(egui::Key::Tab, ctrl | alt), None);
    }

    #[test]
    fn alt_arrows_go_round_the_list() {
        let order = [None, Some(A), Some(B)];
        assert_eq!(step(&order, Some(None), true), Some(Some(A)));
        assert_eq!(step(&order, Some(Some(B)), true), Some(None));
        assert_eq!(step(&order, Some(None), false), Some(Some(B)));
        assert_eq!(step(&order, Some(Some(A)), false), Some(None));
        // from Contacts: the first or the last
        assert_eq!(step(&order, None, true), Some(None));
        assert_eq!(step(&order, None, false), Some(Some(B)));
        // a conversation the search hides: from the top
        assert_eq!(step(&[Some(A), Some(B)], Some(None), true), Some(Some(A)));
        // nothing else to show
        assert_eq!(step(&[None], Some(None), true), None);
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn ctrl_w_shows_the_conversation_below_then_above() {
        let order = [None, Some(A), Some(B), Some(C)];
        assert_eq!(after_close(&order, A), Some(B));
        assert_eq!(after_close(&order, C), Some(B));
        assert_eq!(after_close(&[None, Some(A)], A), None);
        assert_eq!(after_close(&[Some(A)], A), None);
        // closed while the search hid it
        assert_eq!(after_close(&[None, Some(B)], A), None);
    }
}
