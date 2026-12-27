// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llui/llfolderview.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lltexturectrl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The keyboard in the picker's list, after LLFolderView::handleKeyHere
//! (indra/llui/llfolderview.cpp, originally LGPL 2.1) and
//! LLFloaterTexturePicker::handleKeyHere (indra/newview/lltexturectrl.cpp,
//! originally LGPL 2.1), which Firestorm and Alchemy leave as the Second
//! Life viewer has them. A click in the list gives it the keyboard, so the
//! arrows no longer reach the avatar. Up and Down go to the row above or
//! below and choose it as a click does; Right opens a folder; Left closes
//! it, or from an item or a closed folder goes to its parent. Up from the
//! top row gives the keyboard to the filter field, and Down or Enter in the
//! field gives it to the list. Home, End, Page Up and Page Down only scroll.
//!
//! Aurora's picker selects no folder: on a folder row the keyboard's place
//! is an outline (`TexturePicker::key_folder`), and the chosen texture
//! keeps its highlight. Greyed-out rows, which the reference viewers do not
//! list, are stepped over.

use uuid::Uuid;

/// The rows' height (`show_rows` in `TexturePicker::show`).
pub(super) const ROW: f32 = 22.0;

/// A listed row, as far as the keys need it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    /// A row of the Local tab (its header or one of its files).
    pub local: bool,
    pub id: Uuid,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
    /// The folder has rows below it to show.
    pub branches: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

/// What an arrow does from the row `current`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Move {
    /// The keyboard goes to this row.
    To(usize),
    /// This folder opens or closes.
    Fold(usize),
    /// Up from the top row: the filter field takes the keyboard
    /// (LLFloaterTexturePicker::handleKeyHere, `focusFirstItem`).
    Filter,
}

/// LLFolderView::handleKeyHere for the four arrows. `usable` is whether a
/// row can take the keyboard (a greyed-out item cannot). With no row yet,
/// Down takes the first one, as Down in the filter field selects the root
/// folder there.
pub(super) fn step(rows: &[Row], current: Option<usize>, key: Key, usable: impl Fn(usize) -> bool) -> Option<Move> {
    let current = current.filter(|at| *at < rows.len());
    match (key, current) {
        (Key::Down, None) => (0..rows.len()).find(|i| usable(*i)).map(Move::To),
        (Key::Down, Some(at)) => (at + 1..rows.len()).find(|i| usable(*i)).map(Move::To),
        (Key::Up, None) => Some(Move::Filter),
        (Key::Up, Some(at)) => Some((0..at).rev().find(|i| usable(*i)).map_or(Move::Filter, Move::To)),
        (Key::Right, Some(at)) => (rows[at].folder && rows[at].branches && !rows[at].open).then_some(Move::Fold(at)),
        (Key::Left, Some(at)) if rows[at].folder && rows[at].open => Some(Move::Fold(at)),
        (Key::Left, Some(at)) => (0..at)
            .rev()
            .find(|i| rows[*i].local == rows[at].local && rows[*i].depth < rows[at].depth)
            .map(Move::To),
        _ => None,
    }
}

/// Where the list scrolls, as it was last drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct View {
    pub offset: f32,
    pub height: f32,
    pub content: f32,
}

impl View {
    fn clamp(self, offset: f32) -> f32 {
        offset.clamp(0.0, (self.content - self.height).max(0.0))
    }

    /// LLFolderView::scrollToShowSelection: the offset that brings row
    /// `index` into view, None when it already is (or nothing was drawn yet).
    pub fn show_row(self, index: usize) -> Option<f32> {
        if self.height <= 0.0 {
            return None;
        }
        let top = index as f32 * ROW;
        if top < self.offset {
            Some(self.clamp(top))
        } else if top + ROW > self.offset + self.height {
            Some(self.clamp(top + ROW - self.height))
        } else {
            None
        }
    }

    /// Home, End, Page Up and Page Down scroll the list and leave the
    /// selection alone (`goToTop`, `goToBottom`, `pageUp(30)` and
    /// `pageDown(30)`: a page less 30 pixels kept in view).
    pub fn scroll(self, key: Key) -> Option<f32> {
        let page = (self.height - 30.0).max(ROW);
        let offset = match key {
            Key::Home => 0.0,
            Key::End => f32::MAX,
            Key::PageUp => self.offset - page,
            Key::PageDown => self.offset + page,
            _ => return None,
        };
        (self.height > 0.0).then(|| self.clamp(offset))
    }
}

fn focus_id() -> egui::Id {
    egui::Id::unique("texture_picker_list_focus")
}

/// Gives the list the keyboard.
pub(super) fn take(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.request_focus(focus_id()));
}

/// The list's focus target, registered before its rows so that their clicks
/// go first: a click on the list's empty space gives it the keyboard (a row
/// does it itself, `take`). egui takes the focus away on a press elsewhere,
/// on Tab and on Escape. Returns whether the list has the keyboard.
pub(super) fn list_focus(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let response = ui.interact(rect, focus_id(), egui::Sense::click());
    if response.has_focus() {
        // The arrows are the list's, not egui's moves from one widget to
        // the next. egui takes the filter only from a widget that already
        // had the focus in the last frame, so it is given at each one.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus_id(),
                egui::EventFilter {
                    vertical_arrows: true,
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    } else if response.clicked() && ui.input(|i| i.pointer.any_click()) {
        take(ui.ctx());
    }
    focused(ui)
}

/// The list has the keyboard, and nothing above it does (a name being
/// edited in a row, an open menu).
pub(super) fn focused(ui: &egui::Ui) -> bool {
    ui.is_enabled()
        && ui.memory(|m| m.has_focus(focus_id()) && m.allows_interaction(ui.layer_id()))
        && !ui.ctx().text_edit_focused()
        && !egui::Popup::is_any_open(ui.ctx())
}

/// The list's keys pressed this frame, taken from the input: the arrows and
/// the scrolling keys, alone (a held key repeats).
pub(super) fn presses(ui: &egui::Ui) -> Vec<Key> {
    let mut keys = Vec::new();
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !modifiers.is_none() {
                return true;
            }
            let key = match key {
                egui::Key::ArrowUp => Key::Up,
                egui::Key::ArrowDown => Key::Down,
                egui::Key::ArrowLeft => Key::Left,
                egui::Key::ArrowRight => Key::Right,
                egui::Key::Home => Key::Home,
                egui::Key::End => Key::End,
                egui::Key::PageUp => Key::PageUp,
                egui::Key::PageDown => Key::PageDown,
                _ => return true,
            };
            keys.push(key);
            false
        });
    });
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u128, depth: usize, folder: bool, open: bool) -> Row {
        Row {
            local: false,
            id: Uuid::from_u128(id),
            depth,
            folder,
            open,
            branches: folder,
        }
    }

    /// Inventory › Textures (open) › two items, then a closed folder and an
    /// item of the root.
    fn rows() -> Vec<Row> {
        vec![
            row(1, 0, true, true),
            row(2, 1, true, true),
            row(10, 2, false, false),
            row(11, 2, false, false),
            row(3, 1, true, false),
            row(12, 1, false, false),
        ]
    }

    #[test]
    fn up_and_down_follow_the_rows_and_hold_at_the_bottom() {
        let rows = rows();
        let all = |_| true;
        assert_eq!(step(&rows, Some(2), Key::Down, all), Some(Move::To(3)));
        assert_eq!(
            step(&rows, Some(3), Key::Down, all),
            Some(Move::To(4)),
            "a folder row takes the keyboard too"
        );
        assert_eq!(step(&rows, Some(5), Key::Down, all), None, "the last row holds");
        assert_eq!(step(&rows, Some(3), Key::Up, all), Some(Move::To(2)));
        assert_eq!(
            step(&rows, None, Key::Down, all),
            Some(Move::To(0)),
            "with no row yet, Down takes the first"
        );
    }

    #[test]
    fn up_from_the_top_row_goes_to_the_filter_field() {
        let rows = rows();
        assert_eq!(step(&rows, Some(0), Key::Up, |_| true), Some(Move::Filter));
        assert_eq!(step(&rows, None, Key::Up, |_| true), Some(Move::Filter));
        assert_eq!(step(&[], None, Key::Down, |_| true), None, "an empty list has nowhere to go");
    }

    #[test]
    fn greyed_out_rows_are_stepped_over() {
        let rows = rows();
        let usable = |i: usize| i != 3 && i != 0;
        assert_eq!(step(&rows, Some(2), Key::Down, usable), Some(Move::To(4)));
        assert_eq!(step(&rows, Some(4), Key::Up, usable), Some(Move::To(2)));
        assert_eq!(step(&rows, Some(1), Key::Up, usable), Some(Move::Filter), "nothing usable above");
    }

    #[test]
    fn right_opens_and_left_closes_or_climbs_to_the_parent() {
        let rows = rows();
        let all = |_| true;
        assert_eq!(step(&rows, Some(4), Key::Right, all), Some(Move::Fold(4)), "a closed folder opens");
        assert_eq!(step(&rows, Some(1), Key::Right, all), None, "an open folder stays open");
        assert_eq!(step(&rows, Some(2), Key::Right, all), None, "an item has nothing to open");
        assert_eq!(step(&rows, Some(1), Key::Left, all), Some(Move::Fold(1)), "an open folder closes");
        assert_eq!(
            step(&rows, Some(3), Key::Left, all),
            Some(Move::To(1)),
            "an item goes to its folder"
        );
        assert_eq!(
            step(&rows, Some(4), Key::Left, all),
            Some(Move::To(0)),
            "a closed folder goes to its parent"
        );
        assert_eq!(step(&rows, Some(5), Key::Left, all), Some(Move::To(0)));
        let mut closed = rows.clone();
        closed[0].open = false;
        assert_eq!(step(&closed, Some(0), Key::Left, all), None, "the top folder has no parent row");
        let mut empty = rows;
        empty[4].branches = false;
        assert_eq!(
            step(&empty, Some(4), Key::Right, all),
            None,
            "a folder with nothing to show does not open"
        );
    }

    #[test]
    fn a_local_file_climbs_to_the_local_header_only() {
        let local = |id: u128, depth: usize, folder: bool| Row {
            local: true,
            id: Uuid::from_u128(id),
            depth,
            folder,
            open: folder,
            branches: folder,
        };
        let rows = vec![local(0, 0, true), local(20, 1, false), local(21, 1, false)];
        assert_eq!(step(&rows, Some(2), Key::Left, |_| true), Some(Move::To(0)));
        assert_eq!(step(&rows, Some(0), Key::Left, |_| true), Some(Move::Fold(0)));
    }

    #[test]
    fn a_row_out_of_view_scrolls_just_into_it() {
        let view = View {
            offset: 220.0,
            height: 110.0,
            content: 2200.0,
        };
        assert_eq!(view.show_row(12), None, "already in view");
        assert_eq!(view.show_row(9), Some(198.0), "a row above comes to the top");
        assert_eq!(view.show_row(15), Some(242.0), "a row below comes to the bottom");
        assert_eq!(View::default().show_row(3), None, "nothing drawn yet");
    }

    #[test]
    fn the_scrolling_keys_move_by_a_page_and_stop_at_the_ends() {
        let view = View {
            offset: 220.0,
            height: 110.0,
            content: 2200.0,
        };
        assert_eq!(view.scroll(Key::Home), Some(0.0));
        assert_eq!(view.scroll(Key::End), Some(2090.0));
        assert_eq!(view.scroll(Key::PageDown), Some(300.0), "a page less the 30 pixels kept");
        assert_eq!(view.scroll(Key::PageUp), Some(140.0));
        let top = View { offset: 10.0, ..view };
        assert_eq!(top.scroll(Key::PageUp), Some(0.0));
        assert_eq!(view.scroll(Key::Down), None, "the arrows are not scrolling keys");
        let short = View {
            offset: 0.0,
            height: 110.0,
            content: 66.0,
        };
        assert_eq!(short.scroll(Key::End), Some(0.0), "a list that fits does not scroll");
    }
}
