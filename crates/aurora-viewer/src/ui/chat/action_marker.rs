// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Visible native link actions, requested in addition to the Legacy
//! Viewer's LLUrlEntryAgent::getTooltip. Markers describe the parsed target,
//! including a labelled link, and are presentation only when copying chat.

use crate::slapp::{AgentVerb, AppLink};
use egui::{Color32, FontId, Response, TextFormat, Ui, text::LayoutJob};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Profile,
    Im,
    Pay,
    OfferTeleport,
    AddFriend,
    RemoveFriend,
    BlockResident,
    UnblockResident,
    BlockObject,
    UnblockObject,
    Report,
    Group,
    Parcel,
    Object,
    Inventory,
    Experience,
    Classified,
    Event,
    Map,
    Channel,
    Search,
    Preferences,
    Blocked,
    Unsupported,
    Place,
    Teleport,
}

impl Action {
    pub fn app(link: &AppLink) -> Self {
        match link {
            AppLink::Agent { verb, .. } => match verb {
                AgentVerb::Im => Self::Im,
                AgentVerb::Pay => Self::Pay,
                AgentVerb::OfferTeleport => Self::OfferTeleport,
                AgentVerb::RequestFriend => Self::AddFriend,
                AgentVerb::RemoveFriend => Self::RemoveFriend,
                AgentVerb::Mute => Self::BlockResident,
                AgentVerb::Unmute => Self::UnblockResident,
                AgentVerb::Block(_) => Self::BlockObject,
                AgentVerb::Unblock(_) => Self::UnblockObject,
                AgentVerb::ReportAbuse => Self::Report,
            },
            AppLink::Group(_) => Self::Group,
            AppLink::Parcel(_) => Self::Parcel,
            AppLink::ObjectIm(_) => Self::Object,
            AppLink::Inventory { .. } | AppLink::InventoryShow => Self::Inventory,
            AppLink::Experience(_) => Self::Experience,
            AppLink::Classified(_) => Self::Classified,
            AppLink::Event(_) => Self::Event,
            AppLink::WorldMap { .. } => Self::Map,
            AppLink::Chat { .. } => Self::Channel,
            AppLink::Search { .. } | AppLink::AreaSearch(_) => Self::Search,
            AppLink::Preferences(_) | AppLink::PreferencesSearch(_) => Self::Preferences,
            AppLink::Blocked(_) => Self::Blocked,
            AppLink::Unsupported => Self::Unsupported,
        }
    }

    pub fn place(teleport: bool) -> Self {
        if teleport { Self::Teleport } else { Self::Place }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Profile => "user-filled",
            Self::Im => "message-circle-filled",
            Self::Channel => "speakerphone",
            Self::Pay => "coin-filled",
            Self::OfferTeleport => "send-filled",
            Self::Teleport => "location-filled",
            Self::AddFriend => "user-plus",
            Self::RemoveFriend => "user-minus",
            Self::BlockResident | Self::BlockObject | Self::Blocked => "ban",
            Self::UnblockResident | Self::UnblockObject => "circle-check-filled",
            Self::Report => "flag-filled",
            Self::Group => "users-group",
            Self::Parcel | Self::Place => "map-pin-filled",
            Self::Object => "zoom-scan-filled",
            Self::Inventory => "briefcase-filled",
            Self::Experience => "layout-grid-filled",
            Self::Classified => "article-filled",
            Self::Event => "calendar-event-filled",
            Self::Map => "map",
            Self::Search => "search-filled",
            Self::Preferences => "settings-filled",
            Self::Unsupported => "help-circle-filled",
        }
    }

    pub fn paint(self, painter: &egui::Painter, rect: egui::Rect, color: Color32) {
        if let Some(icon) = crate::ui::icons::global(self.icon()) {
            painter.image(
                icon.id(),
                rect.shrink(1.0),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                color,
            );
        }
    }
}

/// Reserve the icon without a word or a break before the link text.
/// Keep the text's own font metrics: a larger invisible glyph raises the
/// row height and shifts a link away from the surrounding sentence.
pub(super) fn reserve_icon(job: &mut LayoutJob, size: f32, lead: f32) {
    job.append(
        "M",
        lead,
        TextFormat {
            font_id: FontId::proportional(size),
            color: Color32::TRANSPARENT,
            ..Default::default()
        },
    );
}

/// One wrapping, clickable atom: marker and destination share interaction
/// and cannot separate into unrelated controls. Selection copies `text`.
///
/// `drag`: the link is also dragged (a resident's name, dropped on a contact
/// set). Its rows take the drag as they are allocated: `Response::interact`
/// on the response of a link that wraps registers the box around all its
/// rows, from the left edge of the next row up to the end of this one, over
/// the names and links before it on its first row (#6100).
#[allow(clippy::too_many_arguments)]
pub(super) fn link(
    ui: &mut Ui,
    action: Action,
    text: &str,
    size: f32,
    color: Color32,
    background: Option<Color32>,
    emphasis: crate::ui::fonts::TextEmphasis,
    drag: bool,
) -> Response {
    let behind = super::select::atom_begin(ui);
    let mut job = LayoutJob::default();
    reserve_icon(&mut job, size, 0.0);
    job.append(
        text,
        2.0,
        TextFormat {
            background: background.unwrap_or(Color32::TRANSPARENT),
            valign: ui.text_valign(),
            ..emphasis.format(ui.ctx(), size, color)
        },
    );
    let sense = if drag {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (origin, galley, response) = super::select::wrapping_label(ui, job.into(), ui.wrap_mode(), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), text));
    if ui.is_rect_visible(response.rect) {
        let underline = if response.hovered() || response.has_focus() {
            egui::Stroke::new(1.0, color)
        } else {
            egui::Stroke::NONE
        };
        ui.painter()
            .add(egui::epaint::TextShape::new(origin, galley.clone(), color).with_underline(underline));
        if let Some(slot) = super::range_rects(&galley, origin, 0..1).first() {
            action.paint(
                ui.painter(),
                egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(size)),
                color,
            );
        }
    }
    super::select::atom_end_rows(ui, behind, text, super::select::row_rects(&galley, origin));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of the painted texts that hold `needle`, in screen space.
    fn rows_of(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Vec<egui::Rect> {
        fn walk(shape: &egui::Shape, needle: &str, out: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                    out.extend(
                        t.galley
                            .rows
                            .iter()
                            .filter(|r| !r.glyphs.is_empty())
                            .map(|r| r.rect().translate(t.pos.to_vec2())),
                    );
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, needle, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, needle, &mut out));
        out
    }

    /// Two mentions in one line, the second wrapped after its marker: a
    /// click on any row of either name opens that name, and the text before
    /// them takes no click of theirs (#6100).
    #[test]
    fn every_row_of_each_link_takes_its_click() {
        let theme = crate::theme::Theme::default();
        for width in (140..420).step_by(3) {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let mut clicked: Vec<&'static str> = Vec::new();
            let frame = |events: Vec<egui::Event>, clicked: &mut Vec<&'static str>| {
                crate::ui::login::test_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.allocate_ui(egui::vec2(width as f32, 400.0), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                // as a conversation's text rows (emoji::text_rows_in)
                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
                                ui.label("Demo Sender");
                                for (name, after) in [
                                    (" @Near Tester ", "first words"),
                                    (" @Far Away Tester ", "and a few more words after it"),
                                ] {
                                    let r = link(
                                        ui,
                                        Action::Profile,
                                        name,
                                        14.0,
                                        Color32::WHITE,
                                        Some(Color32::DARK_GRAY),
                                        false.into(),
                                        true,
                                    );
                                    // as the chat's `name_menu`: a resident's
                                    // link is a drag source too
                                    crate::ui::contacts::drag::person_source(&r, uuid::Uuid::from_u128(name.len() as u128));
                                    if r.clicked() {
                                        clicked.push(name);
                                    }
                                    ui.label(after);
                                }
                            });
                        });
                    },
                ))
            };
            let shapes = frame(Vec::new(), &mut clicked).shapes;
            let click = |at: egui::Pos2, clicked: &mut Vec<&'static str>| {
                clicked.clear();
                let press = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(vec![egui::Event::PointerMoved(at)], clicked);
                frame(vec![press(true)], clicked);
                frame(vec![press(false)], clicked);
            };
            // the sender's name, before both links, opens neither
            let sender = rows_of(&shapes, "Demo Sender")[0];
            click(sender.center(), &mut clicked);
            assert!(
                clicked.is_empty(),
                "{clicked:?} took the click on the text before it at width {width}"
            );
            for name in [" @Near Tester ", " @Far Away Tester "] {
                let rows = rows_of(&shapes, name.trim());
                assert!(!rows.is_empty(), "{name} painted at width {width}");
                for row in rows {
                    // the marker's reserved "M" is the first row's first glyph
                    let at = egui::pos2(row.right() - 6.0, row.center().y);
                    click(at, &mut clicked);
                    assert_eq!(clicked, vec![name], "click at {at:?} (row {row:?}) at width {width}");
                }
            }
        }
    }
}
