// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fschathistory.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The button back to the latest messages (#558): it rises over the bottom
//! of a conversation once others wrote while the reader was away from its
//! end, says how many messages came in since, and brings the end back in
//! sight. Scrolled up with nothing new, it stays hidden, never over the
//! text being read (#2364). The Legacy Viewer has none: its history only
//! follows the end while it is there (FSChatHistory::appendMessage,
//! mScrollToBottom).

use crate::theme::Palette;
use crate::ui::widgets;

const HEIGHT: f32 = 28.0;
/// Its gap above the bottom of the lines.
const MARGIN: f32 = 10.0;
/// How far it rises while it fades in.
const RISE: f32 = 6.0;

/// The button over the bottom of `area`, the lines in sight, when `arrived`
/// messages from others came in since the reader left the end, or when the
/// reader can return to a saved reading position. True when it was clicked.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, id: egui::Id, area: egui::Rect, arrived: usize, back: bool) -> bool {
    // for two frames running: a conversation just shown stands off its end
    // for one frame, until the scroll area sticks to it
    let away = arrived > 0;
    let away_id = id.with("away");
    let frames = if away {
        ui.data(|d| d.get_temp::<u8>(away_id)).unwrap_or(0).saturating_add(1)
    } else {
        0
    };
    ui.data_mut(|d| d.insert_temp(away_id, frames));
    let wanted = back || frames >= 2;
    let t = ui.ctx().animate_bool_with_time(id, wanted, 0.15);
    // while it fades out, the words it had (the count is gone at once)
    let label_id = id.with("label");
    let (label, up) = if wanted {
        let label = if back {
            aurora_i18n::tr!("ui-chat-back-to-reading-position").to_owned()
        } else {
            aurora_i18n::tr!("ui-chat-latest-new", count = arrived)
        };
        ui.data_mut(|d| d.insert_temp(label_id, (label.clone(), back)));
        (label, back)
    } else {
        ui.data(|d| d.get_temp::<(String, bool)>(label_id)).unwrap_or_default()
    };
    if t == 0.0 {
        return false;
    }
    let icon = if up { "arrow-up" } else { "arrow-down" };
    let width = widgets::action_button_fit(ui, icon, &label).min(area.width() - 2.0 * MARGIN);
    let bottom = area.bottom() - MARGIN + (1.0 - t) * RISE;
    let rect = egui::Rect::from_min_size(
        egui::pos2(area.center().x - width / 2.0, bottom - HEIGHT),
        egui::vec2(width, HEIGHT),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    child.multiply_opacity(t);
    let resp = widgets::action_button(&mut child, p, icon, &label, widgets::ActionKind::Flat, rect.size());
    wanted && resp.clicked()
}
