// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] [Alchemy] llui/lltabcontainer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Who waits out of the view of the Conversations list: a new conversation
//! takes its place among the others, so its entry may be scrolled out of
//! sight, with only a sound to tell. A button at that edge of the list
//! names the resident ("Kira Vale ↓"), or counts the unread conversations
//! there, and scrolls to them. It speaks of who waits and never of
//! messages, so that it is not read as `latest.rs`' "1 new message".
//!
//! LLTabContainer::draw marks its arrows as flashing while a tab beyond
//! them flashes (the same in Firestorm and Alchemy; horizontal tabs only).
//! Here it stays until the entry is in sight or read, in every chat style.
//! It scrolls without opening the conversation: opening would mark it read. The nearby chat does not count: in a busy place it always has
//! unread lines, and the button would never go.

use super::sidebar::Kind;
use crate::theme::Palette;
use crate::ui::widgets;
use crate::world::World;
use std::collections::HashMap;
use uuid::Uuid;

const HEIGHT: f32 = 26.0;
/// Its gap from the edge of the list, and from its sides.
const MARGIN: f32 = 4.0;
/// The room at the ends of its face, and between its parts.
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
const PIC: f32 = 18.0;
const ARROW: f32 = 13.0;
const TEXT: f32 = 12.0;
/// Narrower than this (the rail of pictures), the arrow and the number only.
const NAME_ROOM: f32 = 100.0;
/// There, its gap from the sides and between its parts, and the most it
/// counts ("9+"): two digits more would push the arrow out.
const TIGHT: f32 = 2.0;
const TIGHT_MOST: usize = 9;
/// The names its tooltip lists.
const TIP_NAMES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Above,
    Below,
}

/// An unread conversation of the list, and the place of its entry.
#[derive(Clone, Debug)]
struct Waiting {
    id: Uuid,
    kind: Kind,
    name: String,
    rect: egui::Rect,
}

/// What the button of one side says.
#[derive(Clone, Debug, PartialEq)]
struct Pill {
    /// The conversation a click scrolls to.
    target: Uuid,
    /// The one it names; none when it counts them.
    named: Option<(Kind, String)>,
    /// How many wait on that side, and their names from the nearest.
    count: usize,
    names: Vec<String>,
}

/// The button of `side` for the entries `waiting` around the list's `view`:
/// those more than half out of it. A private message comes before the
/// groups and the conferences, which can have news all day: the only one
/// there is named whatever else waits, and a click goes to the nearest.
fn pill(waiting: &[Waiting], view: egui::Rect, side: Side) -> Option<Pill> {
    let beyond = |w: &Waiting| match side {
        Side::Above => view.top() - w.rect.center().y,
        Side::Below => w.rect.center().y - view.bottom(),
    };
    let mut out: Vec<&Waiting> = waiting.iter().filter(|w| beyond(w) > 0.0).collect();
    out.sort_by(|a, b| beyond(a).total_cmp(&beyond(b)));
    let mut private = out.iter().filter(|w| w.kind == Kind::Private);
    let (first, others) = (private.next(), private.next().is_some());
    let target = first.or(out.first())?;
    let named = if first.is_some() { !others } else { out.len() == 1 };
    Some(Pill {
        target: target.id,
        named: named.then(|| (target.kind, target.name.clone())),
        count: out.len(),
        names: out.iter().map(|w| w.name.clone()).collect(),
    })
}

/// The list's unread conversations this frame and where its buttons stand.
#[derive(Debug, Default)]
pub(super) struct OutOfView {
    waiting: Vec<Waiting>,
    /// The conversation a button was clicked for: the list scrolls to it.
    go: Option<Uuid>,
    /// What each button said last, while it fades out.
    last: [Option<Pill>; 2],
}

impl OutOfView {
    /// Before the list's entries.
    pub(super) fn begin(&mut self) {
        self.waiting.clear();
    }

    /// An entry of the list with `unread` messages (0: shown or read) at
    /// `resp`. Scrolls to it, in the middle of the list, when its button
    /// was clicked: at an edge, the button for the next ones would cover it.
    pub(super) fn entry(&mut self, id: Uuid, kind: Kind, name: &str, unread: usize, resp: &egui::Response) {
        if self.go == Some(id) {
            self.go = None;
            resp.scroll_to_me(Some(egui::Align::Center));
        }
        if unread > 0 {
            self.waiting.push(Waiting {
                id,
                kind,
                name: name.to_owned(),
                rect: resp.rect,
            });
        }
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.targets() == [None, None]
    }

    /// Where the buttons of the top and the bottom edge lead.
    #[cfg(test)]
    pub(super) fn targets(&self) -> [Option<Uuid>; 2] {
        [0, 1].map(|i| self.last[i].as_ref().map(|p| p.target))
    }

    /// The buttons over the edges of `view`, the part of the list in sight,
    /// after its entries. `hidden`: an entry is being dragged, which scrolls
    /// the list at its edges and drops under the pointer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        pics: &HashMap<Uuid, egui::TextureHandle>,
        images: &HashMap<Uuid, egui::TextureHandle>,
        view: egui::Rect,
        hidden: bool,
    ) {
        // its entry is gone (closed, or filtered by the search)
        self.go = None;
        if ui.is_sizing_pass() {
            return;
        }
        for (slot, side) in [Side::Above, Side::Below].into_iter().enumerate() {
            let now = if hidden { None } else { pill(&self.waiting, view, side) };
            let wanted = now.is_some();
            let id = egui::Id::unique(("conversations_out_of_view", side));
            let t = ui.ctx().animate_bool_with_time(id, wanted, 0.15);
            if wanted {
                self.last[slot] = now;
            }
            if t == 0.0 {
                self.last[slot] = None;
                continue;
            }
            let Some(pill) = &self.last[slot] else { continue };
            if button(ui, p, world, pics, images, view, side, pill, t) && wanted {
                self.go = Some(pill.target);
                ui.ctx().request_repaint();
            }
        }
    }
}

/// One button, `t` of the way in. True when it was clicked.
#[allow(clippy::too_many_arguments)]
fn button(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    view: egui::Rect,
    side: Side,
    pill: &Pill,
    t: f32,
) -> bool {
    let all = aurora_i18n::tr!("ui-chat-unread-out-of-view", count = pill.count);
    let font = egui::FontId::proportional(TEXT);
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
    };
    let narrow = view.width() - 2.0 * MARGIN < NAME_ROOM;
    let (margin, pad, gap) = if narrow { (TIGHT / 2.0, TIGHT, TIGHT) } else { (MARGIN, PAD, GAP) };
    let room = view.width() - 2.0 * margin;
    let ends = 2.0 * pad + gap + ARROW;
    let others = match pill.count {
        0 | 1 => String::new(),
        n => format!("+{}", n - 1),
    };
    let others_w = if others.is_empty() { 0.0 } else { GAP + measure(&others) };
    // the name beside its picture, cut if need be; else the count in words,
    // or its number alone where the words do not fit
    let named = pill.named.as_ref().filter(|_| !narrow);
    let (label, lead, tail) = match named {
        Some((_, name)) => (name.clone(), PIC + GAP, others_w),
        None if !narrow && measure(&all) + ends <= room => (all.clone(), 0.0, 0.0),
        None if pill.count > TIGHT_MOST => (format!("{TIGHT_MOST}+"), 0.0, 0.0),
        None => (pill.count.to_string(), 0.0, 0.0),
    };
    let text_w = measure(&label).min(room - ends - lead - tail).max(0.0);
    let size = egui::vec2((lead + text_w + tail + ends).min(room), HEIGHT);
    // it comes in from its edge
    let slide = (1.0 - t) * GAP;
    let y = match side {
        Side::Above => view.top() + MARGIN - slide,
        Side::Below => view.bottom() - MARGIN - HEIGHT + slide,
    };
    let rect = egui::Rect::from_min_size(egui::pos2(view.center().x - size.x / 2.0, y), size);
    // an id of its own: one counted from the widgets before it would change
    // under the pointer when the button of the other edge comes or goes
    let id = egui::Id::unique(("conversations_out_of_view_button", side));
    let mut child = ui.new_child(egui::UiBuilder::new().scope_id(id).max_rect(rect));
    child.multiply_opacity(t);
    let ui = &mut child;
    // the theme's main button, its content painted over its face: the flat
    // one blended in with the entries behind it (the human's remark)
    let resp = widgets::action_button(ui, p, "", "", widgets::ActionKind::Primary, rect.size());
    // it takes the drags too: else the entry beneath, which senses them, is
    // hovered with it (its name shown as the tooltip) and carried off by a
    // press that moves
    let resp = resp.interact(egui::Sense::drag());
    // who waits, for its tooltip and the screen readers
    let mut who = all.clone();
    for name in pill.names.iter().take(TIP_NAMES) {
        who.push('\n');
        who.push_str(name);
    }
    if pill.names.len() > TIP_NAMES {
        who.push_str("\n…");
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &who));
    let y = rect.center().y;
    let mut x = rect.left() + pad;
    if let Some((kind, name)) = named {
        let pic = egui::Rect::from_min_size(egui::pos2(x, y - PIC / 2.0), egui::Vec2::splat(PIC));
        match kind {
            Kind::Private => widgets::avatar_disc(ui, p, pic, pics.get(&pill.target), name, false),
            Kind::Group => {
                let insignia = super::sidebar::group_insignia(world, &pill.target).and_then(|i| images.get(&i));
                super::sidebar::paint_group_picture(ui, p, pic, insignia, ARROW);
            }
            Kind::Conference => super::thread::paint_icon(ui.painter(), "users", pic.shrink(2.0), p.on_accent),
        }
        x += lead;
    }
    // (a point to spare: the width measured is the text's own; never less
    // than `paint_elided` takes for too narrow to read, a lone "1" is)
    widgets::paint_elided(ui, &label, egui::pos2(x, y), (text_w + 1.0).max(TEXT), font.clone(), p.on_accent);
    x += text_w;
    if tail > 0.0 {
        widgets::paint_elided(ui, &others, egui::pos2(x + GAP, y), tail.max(TEXT), font, p.on_accent);
        x += tail;
    }
    let arrow = match side {
        Side::Above => "arrow-up",
        Side::Below => "arrow-down",
    };
    let at = egui::Rect::from_center_size(egui::pos2(x + gap + ARROW / 2.0, y), egui::Vec2::splat(ARROW));
    super::thread::paint_icon(ui.painter(), arrow, at, p.on_accent);
    resp.on_hover_text(who).clicked()
}

#[cfg(test)]
#[path = "out_of_view_tests.rs"]
mod tests;
