// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsradarmenu.cpp, newview/fsradarmenu.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/lllistcontextmenu.cpp, newview/lllistcontextmenu.h,
//   newview/llpanelpeople.cpp, newview/llpanelpeople.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The pieces the lists of People share in Aurora's look (the mock-up's
//! rows): a row's face, its round picture and status dot, its two lines of
//! names, the fixed controls laid out from the right edge (what does not
//! fit folds into "+2" or steps aside), the quick actions over the names
//! of the row under the pointer, and the Ctrl / Shift selection.

use crate::theme::Palette;
use crate::ui::context::{self, AvatarList};
use crate::ui::{menu, presence, widgets};
use crate::world::World;
use crate::world::names::NameScope;
use egui::{Color32, FontId, Pos2, Rect, Sense, Vec2};
use uuid::Uuid;

/// Height of a row, and the gap between two (Near you's).
pub(super) use super::nearby::{RICH_GAP, RICH_H};
/// What the names keep at least, and the gap after them.
pub(super) const NAMES_MIN: f32 = 60.0;
const NAMES_GAP: f32 = 6.0;
/// Room left of a row's right edge.
const PAD: f32 = 8.0;
/// One quick action's button, and the room around them in their pill.
pub(super) const BUTTON: Vec2 = Vec2::new(26.0, 24.0);
const ACTIONS_PAD: f32 = 3.0;
/// Width of the "+2" of what does not fit.
pub(super) const MORE_W: f32 = 24.0;
/// Height of a toolbar (search, buttons).
pub(super) const TOOLBAR_H: f32 = 30.0;

/// The side of a contact set's symbol after a name (`SetMark::Icon`).
const SET_ICON: f32 = 12.0;

/// A resident owns the row's interactions and popup, even when sorting or
/// incoming names move it. Positional auto ids can transfer an open menu to
/// the next resident. LLListContextMenu::show retains UUIDs too
/// (indra/newview/lllistcontextmenu.cpp).
pub(super) fn allocate(ui: &mut egui::Ui, id: Uuid, size: Vec2) -> (Rect, egui::Response) {
    let (_, rect) = ui.allocate_space(size);
    let response = ui.interact(rect, ui.scope_id().with(("people-person-row", id)), Sense::click_and_drag());
    (rect, response)
}

/// The name a row of a list shown in `scope` gives: the display name as the
/// name preferences make it (a contact set nickname included), as Near
/// you's rows do.
pub(super) fn display_name(world: &World, scope: NameScope, id: &Uuid) -> String {
    let names = &world.social.avatar_names;
    names
        .get_in(scope, id)
        .map(|n| n.display(&names.options))
        .unwrap_or_else(|| world.social.name_in(scope, id))
}

/// A semi-bold text format (the mock-up's weight 600).
pub(super) fn semibold(ui: &egui::Ui, size: f32, color: Color32) -> egui::TextFormat {
    crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(ui.ctx()), size, color)
}

/// The face of a row: the accent's wash when selected, raised under the
/// pointer, else the field.
pub(super) fn face(ui: &egui::Ui, p: &Palette, rect: Rect, selected: bool, hot: bool) {
    let fill = if selected {
        p.violet.gamma_multiply(0.18)
    } else if hot {
        p.raised.gamma_multiply(0.45)
    } else {
        p.field
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, fill);
}

/// The round picture at the left of a row, with the status dot of a
/// resident when it is known; returns where the names start.
pub(super) fn picture(
    ui: &egui::Ui,
    p: &Palette,
    world: &World,
    scope: NameScope,
    rect: Rect,
    pic: Option<&egui::TextureHandle>,
    id: Uuid,
    name: &str,
    dim: bool,
) -> f32 {
    let disc = Rect::from_center_size(Pos2::new(rect.left() + 8.0 + 15.0, rect.center().y), Vec2::splat(30.0));
    widgets::avatar_disc(ui, p, disc, pic, name, dim);
    let status = presence::of_in(world, scope, &id);
    if status != presence::Status::Unknown {
        presence::paint_dot(ui.painter(), p, disc, status, p.field);
    }
    names_left(rect)
}

/// The names of a row start there (after a 30 px picture).
pub(super) fn names_left(rect: Rect) -> f32 {
    rect.left() + 8.0 + 30.0 + 10.0
}

/// A square tile at the left of a row (a group's insignia, an object): a
/// picture, or `icon` / `initials` on `fill`; returns where the names start.
pub(super) fn tile(
    ui: &egui::Ui,
    p: &Palette,
    rect: Rect,
    pic: Option<&egui::TextureHandle>,
    icon: &str,
    initials: &str,
    fill: Color32,
) -> f32 {
    let tile = Rect::from_center_size(Pos2::new(rect.left() + 8.0 + 15.0, rect.center().y), Vec2::splat(30.0));
    paint_tile(ui, p, tile, pic, icon, initials, fill);
    names_left(rect)
}

/// The tile itself, at any size.
pub(super) fn paint_tile(
    ui: &egui::Ui,
    p: &Palette,
    tile: Rect,
    pic: Option<&egui::TextureHandle>,
    icon: &str,
    initials: &str,
    fill: Color32,
) {
    let radius = ui.visuals().widgets.inactive.corner_radius;
    match pic {
        Some(t) => {
            egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), tile.size()))
                .tint(widgets::PICTURE_TINT)
                .corner_radius(radius)
                .paint_at(ui, tile);
        }
        None => {
            ui.painter().rect_filled(tile, radius, fill);
            if icon.is_empty() {
                let g = ui.painter().layout_job(egui::text::LayoutJob::single_section(
                    initials.to_owned(),
                    semibold(ui, tile.height() * 0.36, p.on_accent),
                ));
                crate::ui::widgets::paint_ink_centered(ui.painter(), g, tile.center(), p.on_accent);
            } else {
                super::radar::icon(ui, icon, tile, tile.height() * 0.45, p.muted);
            }
        }
    }
}

/// The initials of a group's name: its first letter, then that of the next
/// word in capitals ("Loups du Nord": LN), else of the second word.
pub(super) fn initials(name: &str) -> String {
    let letters: Vec<char> = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .collect();
    let Some(first) = letters.first() else {
        return String::new();
    };
    let second = letters[1..].iter().find(|c| c.is_uppercase()).or(letters.get(1));
    std::iter::once(first).chain(second).flat_map(|c| c.to_uppercase()).collect()
}

/// What follows a resident's name for their contact set: the set's symbol
/// in its colour when it has one, else a dot of its colour (#1104).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SetMark {
    Dot(Color32),
    Icon(&'static str, Color32),
}

/// The two lines of a row between `left` and `right`: the first in
/// semi-bold, with a dot of `dot` (a contact set's color) and a tag after
/// it when they fit, the second muted. Returns whether the first was cut.
#[allow(clippy::too_many_arguments)]
pub(super) fn names(
    ui: &egui::Ui,
    p: &Palette,
    rect: Rect,
    left: f32,
    right: f32,
    first: &str,
    color: Color32,
    second: &str,
    dot: Option<Color32>,
    tag: Option<(&str, Color32, Color32)>,
) -> bool {
    person_names(ui, p, rect, left, right, first, color, second, dot.map(SetMark::Dot), tag, None)
}

/// `names` for a resident: a member of the Aurora team or of Linden Lab
/// (`mark`) gets its tag right after the name, which is cut before the
/// tag is (the tag is how the staff is recognized).
#[allow(clippy::too_many_arguments)]
pub(super) fn person_names(
    ui: &egui::Ui,
    p: &Palette,
    rect: Rect,
    left: f32,
    right: f32,
    first: &str,
    color: Color32,
    second: &str,
    set: Option<SetMark>,
    tag: Option<(&str, Color32, Color32)>,
    mark: Option<crate::world::staff::Mark>,
) -> bool {
    let width = (right - left).max(0.0);
    let staff = crate::ui::staff::width(ui, p, mark, 13.0);
    // the tag keeps its place as long as some of the name still shows
    let staff = if staff > 0.0 && width - staff - 6.0 >= 40.0 { staff } else { 0.0 };
    let mut job = egui::text::LayoutJob::single_section(first.to_owned(), semibold(ui, 13.0, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(if staff > 0.0 { width - staff - 6.0 } else { width });
    let name_g = ui.painter().layout_job(job);
    let cut = name_g.elided;
    let mut job = egui::text::LayoutJob::single_section(second.to_owned(), egui::TextFormat::simple(FontId::proportional(11.5), p.muted));
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let second_g = ui.painter().layout_job(job);
    let lines = if second.is_empty() { 0.0 } else { second_g.size().y - 2.0 };
    let top = rect.center().y - (name_g.size().y + lines) / 2.0;
    let (name_w, name_h) = (name_g.size().x, name_g.size().y);
    ui.painter().galley(Pos2::new(left, top), name_g, color);
    if !second.is_empty() {
        ui.painter().galley(Pos2::new(left, top + name_h - 2.0), second_g, p.muted);
    }
    // what follows the name, only where it fits
    let mut x = left + name_w + 6.0;
    let y = top + name_h / 2.0;
    if staff > 0.0
        && let Some(r) = crate::ui::staff::paint_at(ui, ui.painter(), p, mark, Pos2::new(x, y), 13.0)
    {
        x = r.right() + 6.0;
    }
    match set.filter(|_| !cut) {
        Some(SetMark::Dot(c)) if x + 9.0 <= right => {
            ui.painter().circle_filled(Pos2::new(x + 4.5, y), 4.5, c);
            x += 9.0 + 6.0;
        }
        Some(SetMark::Icon(icon, c)) if x + SET_ICON <= right => {
            let cell = Rect::from_min_size(Pos2::new(x, y - SET_ICON / 2.0), Vec2::splat(SET_ICON));
            super::radar::icon(ui, icon, cell, SET_ICON, c);
            x += SET_ICON + 6.0;
        }
        _ => {}
    }
    if let Some((text, ink, fill)) = tag.filter(|_| !cut) {
        let (g, w) = crate::ui::widgets::tag_pill_layout(ui, text, ink);
        let r = Rect::from_min_size(Pos2::new(x, y - 8.0), Vec2::new(w, 16.0));
        if r.right() <= right {
            crate::ui::widgets::paint_tag_pill(ui, g, r, ink, fill);
        }
    }
    cut
}

/// Where the parts of a row's right end go, laid from the right edge: the
/// first of `widths` is the rightmost. What would leave the names less
/// than `NAMES_MIN` does not show: it folds into a "+2" when `fold`, else
/// it steps aside (the parts the sheet and the menu also hold).
#[derive(Debug)]
pub(super) struct End {
    /// One place per part shown, in the order of `widths`.
    pub items: Vec<Rect>,
    /// The "+2" of the others, and how many it stands for.
    pub more: Option<(Rect, usize)>,
    /// Where the names stop.
    pub names_right: f32,
}

pub(super) fn end(row: Rect, names_left: f32, widths: &[f32], gap: f32, fold: bool) -> End {
    end_before(row, names_left + NAMES_MIN + NAMES_GAP, widths, gap, fold)
}

/// Keep the fixed right-side parts after a reserved horizontal strip.
pub(super) fn end_before(row: Rect, minimum_left: f32, widths: &[f32], gap: f32, fold: bool) -> End {
    let right = row.right() - PAD;
    let room = right - minimum_left;
    let total = |k: usize| -> f32 { widths[..k].iter().sum::<f32>() + gap * k.saturating_sub(1) as f32 };
    let n = widths.len();
    let (shown, more) = if total(n) <= room {
        (n, false)
    } else if fold {
        let k = (0..n).rev().find(|k| total(*k) + if *k > 0 { gap } else { 0.0 } + MORE_W <= room);
        match k {
            Some(k) => (k, true),
            None => (0, false),
        }
    } else {
        ((0..n).rev().find(|k| total(*k) <= room).unwrap_or(0), false)
    };
    let mut x = right;
    let items: Vec<Rect> = widths[..shown]
        .iter()
        .map(|w| {
            let r = Rect::from_min_max(Pos2::new(x - w, row.top()), Pos2::new(x, row.bottom()));
            x = r.left() - gap;
            r
        })
        .collect();
    let more = more.then(|| {
        let r = Rect::from_min_max(Pos2::new(x - MORE_W, row.top()), Pos2::new(x, row.bottom()));
        x = r.left() - gap;
        (r, n - shown)
    });
    let leftmost = more.map(|(r, _)| r.left()).or(items.last().map(|r| r.left())).unwrap_or(right);
    End {
        items,
        more,
        names_right: leftmost - NAMES_GAP,
    }
}

/// Paint the "+2" of what folded.
pub(super) fn paint_more(ui: &egui::Ui, p: &Palette, cell: Rect, hidden: usize) {
    let g = ui.painter().layout_job(egui::text::LayoutJob::single_section(
        format!("+{hidden}"),
        semibold(ui, 12.0, p.muted),
    ));
    crate::ui::widgets::paint_ink_centered(ui.painter(), g, cell.center(), p.muted);
}

/// Width of the pill of `n` quick actions.
pub(super) fn actions_width(n: usize) -> f32 {
    n as f32 * (BUTTON.x + ACTIONS_PAD) + ACTIONS_PAD
}

/// Width of a single strip for the chosen button width.
pub(super) fn actions_width_for(count: usize, button_width: f32) -> f32 {
    count as f32 * (button_width + ACTIONS_PAD) + ACTIONS_PAD
}

/// A single horizontal action strip inside the row, without changing its height.
pub(super) fn actions_slot(row: Rect, left: f32, right: f32, count: usize, button: Vec2) -> Rect {
    let width = count as f32 * (button.x + ACTIONS_PAD) + ACTIONS_PAD;
    Rect::from_min_max(Pos2::new((right - width).max(left), row.top()), Pos2::new(right, row.bottom()))
}

/// Keep every button on one line, tightening its hit area only
/// when the usual size does not fit. Icons keep their usual size.
pub(super) fn action_rects(slot: Rect, count: usize, button: Vec2) -> (Rect, Vec<Rect>) {
    let count_f = count.max(1) as f32;
    let button = Vec2::new(
        button.x.min((slot.width() - ACTIONS_PAD * (count_f + 1.0)) / count_f).max(0.0),
        button.y.min(slot.height() - 2.0 * ACTIONS_PAD).max(0.0),
    );
    let size = Vec2::new(count as f32 * (button.x + ACTIONS_PAD) + ACTIONS_PAD, button.y + 2.0 * ACTIONS_PAD);
    let pill = Rect::from_min_size(Pos2::new(slot.right() - size.x, slot.center().y - size.y / 2.0), size);
    let cells = (0..count)
        .map(|i| {
            Rect::from_min_size(
                Pos2::new(
                    pill.left() + ACTIONS_PAD + i as f32 * (button.x + ACTIONS_PAD),
                    pill.top() + ACTIONS_PAD,
                ),
                button,
            )
        })
        .collect();
    (pill, cells)
}

/// The quick actions of the row under the pointer, in their pill at the
/// middle of `slot`: one response per button (`buttons`: icon, tip).
pub(super) fn actions(
    ui: &mut egui::Ui,
    p: &Palette,
    slot: Rect,
    buttons: &[(&str, &str)],
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> Vec<egui::Response> {
    actions_if(ui, p, slot, buttons, salt, |_| true)
}

/// `actions` where the buttons `enabled` refuses are greyed out: their
/// tooltip (the reason) still shows. Such a button still catches the
/// pointer, or a click on it would reach the row under it (a second quick
/// click there is the row's double click, its IM): it senses drags too,
/// which keeps it out of the click sound (`sound_cues`), and the caller
/// ignores its clicks.
pub(super) fn actions_if(
    ui: &mut egui::Ui,
    p: &Palette,
    slot: Rect,
    buttons: &[(&str, &str)],
    salt: impl std::hash::Hash + std::fmt::Debug,
    enabled: impl Fn(usize) -> bool,
) -> Vec<egui::Response> {
    let (pill, cells) = action_rects(slot, buttons.len(), BUTTON);
    ui.painter()
        .rect_filled(pill, ui.visuals().widgets.inactive.corner_radius, p.raised);
    let id = ui.scope_id().with(salt);
    buttons
        .iter()
        .zip(cells)
        .enumerate()
        .map(|(i, ((icon, tip), r))| {
            let on = enabled(i);
            let resp = ui.interact(r, id.with(i), if on { Sense::click() } else { Sense::click_and_drag() });
            if on && resp.hovered() {
                ui.painter().rect_filled(r, widgets::inner_radius(ui.visuals()), p.bar);
            }
            super::radar::icon(ui, icon, r, 14.0, if on { p.ink } else { p.muted_dim });
            let resp = resp.on_hover_text(*tip);
            if on {
                resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                resp
            }
        })
        .collect()
}

/// A deliberate hold opens contact settings; ordinary clicks keep the
/// Legacy list's selection and double-click actions (LLPanelPeople). Past
/// `HOLD_DELAY` a wash spreads from the press along the row, and the sheet
/// opens as it reaches the row's far end.
const HOLD_DELAY: f64 = 0.5;
const HOLD_SPREAD: f64 = 0.6;
const SHEET_HOLD_SECONDS: f64 = HOLD_DELAY + HOLD_SPREAD;
// the wash takes between half a second and a second
const _: () = assert!(HOLD_SPREAD >= 0.5 && HOLD_SPREAD <= 1.0);

/// How far the pointer may wander during a hold.
const HOLD_SLOP: f32 = 6.0;

#[derive(Clone, Copy)]
struct SheetPress {
    started: f64,
    opened: bool,
    /// Where the row was pressed: the wash spreads from there.
    origin: Pos2,
}

/// How far the hold's wash has spread, 0 to 1, `held` seconds into it.
fn hold_spread(held: f64) -> f32 {
    let t = ((held - HOLD_DELAY) / HOLD_SPREAD).clamp(0.0, 1.0) as f32;
    // eased out: quick at first, settling as it reaches the end
    1.0 - (1.0 - t) * (1.0 - t)
}

/// The hold's wash: a soft disc of the accent from the press, reaching the
/// row's farthest corner at `spread` 1, its edge a little brighter.
fn paint_hold(ui: &egui::Ui, row: Rect, origin: Pos2, spread: f32) {
    if spread <= 0.0 {
        return;
    }
    let reach = [row.left_top(), row.right_top(), row.left_bottom(), row.right_bottom()]
        .iter()
        .map(|c| c.distance(origin))
        .fold(0.0, f32::max);
    let r = reach * spread;
    let accent = ui.visuals().selection.bg_fill;
    let painter = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
    painter.circle_filled(origin, r, accent.gamma_multiply(0.16));
    painter.circle_stroke(
        origin,
        r,
        egui::Stroke::new(2.0, accent.gamma_multiply(0.35 * (1.0 - spread * 0.6))),
    );
}

#[derive(Default)]
pub(super) struct RowAction {
    pub sheet: bool,
    pub activate: bool,
}

/// Ctrl toggles, Shift extends, right click selects for the menu. A hold
/// belongs to this response only: moving, leaving the row or using a child
/// button cancels it. Its release cannot also start an IM or a drag.
pub(super) fn select(
    ui: &egui::Ui,
    resp: &egui::Response,
    sel: &mut Vec<Uuid>,
    anchor: &mut Option<Uuid>,
    order: &[Uuid],
    id: Uuid,
) -> RowAction {
    let (now, pressed, down, secondary, mods) = ui.input(|i| {
        (
            i.time,
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.secondary_down(),
            i.modifiers,
        )
    });
    let key = resp.id.with(("contact-sheet-press", id));
    let mut press = ui.ctx().data_mut(|d| d.get_temp::<SheetPress>(key));
    if pressed {
        // egui can give a child the click and its row the potential drag.
        // Being down on the row therefore does not establish click ownership.
        let hovered = ui.ctx().interaction_snapshot(|i| i.hovered.clone());
        let child_clicked = hovered
            .iter()
            .any(|other| *other != resp.id && ui.ctx().read_response(*other).is_some_and(|r| r.sense.senses_click()));
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(resp.rect.center());
        press = (resp.is_pointer_button_down_on() && !child_clicked && !mods.command && !mods.shift && !secondary).then_some(SheetPress {
            started: now,
            opened: false,
            origin,
        });
    }
    let consumed = press.is_some_and(|p| p.opened);
    let mut action = RowAction::default();
    if !consumed {
        // moved away from the press: a drag, not a hold (egui counts a
        // still press longer than its click as a drag too: not here)
        let moved = press.is_some_and(|p| {
            ui.input(|i| i.pointer.interact_pos())
                .is_some_and(|at| at.distance(p.origin) > HOLD_SLOP)
        });
        if !down || secondary || mods.command || mods.shift || !resp.contains_pointer() || moved {
            press = None;
        } else if let Some(p) = &mut press {
            let held = now - p.started;
            if held >= SHEET_HOLD_SECONDS {
                p.opened = true;
                action.sheet = true;
                *sel = vec![id];
                *anchor = Some(id);
            } else if held >= HOLD_DELAY {
                paint_hold(ui, resp.rect, p.origin, hold_spread(held));
                ui.ctx().request_repaint();
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(HOLD_DELAY - held));
            }
        }
    }
    let consumed = consumed || action.sheet;
    ui.ctx().data_mut(|d| {
        d.remove::<SheetPress>(key);
        if down && let Some(press) = press {
            d.insert_temp(key, press);
        }
    });
    if consumed {
        return action;
    }
    // a still hold is not a drag yet, whatever egui counts
    if press.is_none() {
        resp.dnd_set_drag_payload(crate::ui::call_invite::PersonDrag(id));
        // egui started the drag of a still press at its click time, while
        // the hold had it: the hold given up for a move hands the resident
        // to that drag (dnd_set_drag_payload only acts on its first frame)
        if resp.dragged() && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
            egui::DragAndDrop::set_payload(ui.ctx(), crate::ui::call_invite::PersonDrag(id));
        }
    }
    if resp.secondary_clicked() && !sel.contains(&id) {
        *sel = vec![id];
        *anchor = Some(id);
    }
    if resp.clicked() {
        crate::ui::contacts::click_select(sel, anchor, order, id, mods);
    }
    // egui counts clicks across widgets, so opening Contacts before a
    // double click on its first row can count as three clicks.
    action.activate = resp.double_clicked() || resp.triple_clicked();
    action
}

pub(super) fn contact_tip(resp: egui::Response, detail: Option<&str>, extra: impl FnOnce() -> Option<String>) {
    resp.on_hover_ui(|ui| {
        if let Some(detail) = detail {
            ui.label(detail);
        }
        if let Some(extra) = extra() {
            ui.label(extra);
        }
        ui.label(aurora_i18n::tr!("people-edit-contact-hold"));
    });
}

/// The right-click menu of a resident's row: the menu of several when the
/// row is part of a selection of several (menu_fs_radar_multiselect.xml),
/// else the resident's own, as the list shown in `scope` names them.
pub(super) fn person_menu(resp: &egui::Response, p: &Palette, world: &World, scope: NameScope, sel: &[Uuid], id: Uuid) {
    let kind = if world.social.is_friend(&id) {
        AvatarList::Friend
    } else {
        AvatarList::Nearby
    };
    list_menu(resp, p, world, scope, sel, id, kind);
}

/// Also called for clipped rows: an open popup stays at its original click
/// while its resident moves out of the visible part of the list.
pub(super) fn list_menu(resp: &egui::Response, p: &Palette, world: &World, scope: NameScope, sel: &[Uuid], id: Uuid, kind: AvatarList) {
    let several = sel.len() > 1 && sel.contains(&id);
    menu::context_menu(resp, p, |ui| {
        if several {
            context::avatars_menu(ui, p, world, sel);
            // several friends of the friend list: their online status, and
            // the Invisible status, as in the Contacts list's menu
            if scope == NameScope::Roster && sel.iter().all(|id| world.social.is_friend(id)) {
                menu::separator(ui, p);
                for (friend, rights) in context::online_status_items(ui, p, world, sel) {
                    context::request(ui.ctx(), context::CtxAction::GrantRights { friend, rights });
                }
            }
        } else if scope == NameScope::Roster {
            context::avatar_roster_menu(ui, p, world, id, kind);
        } else {
            context::avatar_list_menu(ui, p, world, id, kind);
        }
    });
}

/// The gear of a list's options, as tall as its toolbar.
pub(super) fn gear(ui: &mut egui::Ui, p: &Palette, tip: &str) -> egui::Response {
    let gear = match crate::ui::icons::global("settings-filled") {
        Some(t) => egui::Button::image(egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), Vec2::splat(14.0))).tint(p.ink)),
        None => egui::Button::new(""),
    };
    ui.add(gear.min_size(Vec2::splat(TOOLBAR_H - 2.0))).on_hover_text(tip)
}

/// A line of muted text where a list is empty.
pub(super) fn empty(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MenuHarness {
        frames: crate::ui::widgets::elide_tests::Frames,
        world: World,
        rects: std::collections::HashMap<Uuid, Rect>,
        popups: std::collections::HashMap<Uuid, egui::Id>,
        texts: Vec<crate::ui::widgets::elide_tests::Text>,
    }

    impl MenuHarness {
        fn new() -> Self {
            let frames = crate::ui::widgets::elide_tests::Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            frames.ctx.all_styles_mut(|s| s.animation_time = 0.0);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.agent_id = Uuid::from_u128(99);
            for n in 1..=3 {
                let id = Uuid::from_u128(n);
                world.social.names.insert(id, format!("Resident {n}"));
                world.calls.voice_peers.insert(id);
            }
            world.calls.set_volume(Uuid::from_u128(1), 0.2);
            Self {
                frames,
                world,
                rects: Default::default(),
                popups: Default::default(),
                texts: Vec::new(),
            }
        }

        fn frame(&mut self, order: &[Uuid], events: Vec<egui::Event>) {
            let p = crate::theme::Theme::default().palette();
            self.rects.clear();
            self.popups.clear();
            self.texts = self.frames.run(events, |ui| {
                // Only the first row is visible; sorting may move the menu's
                // owner outside the clip without removing them from the list.
                ui.set_clip_rect(Rect::from_min_size(ui.cursor().min, Vec2::new(600.0, RICH_H)));
                for &id in order {
                    let (rect, resp) = allocate(ui, id, Vec2::new(300.0, RICH_H));
                    self.rects.insert(id, rect);
                    self.popups.insert(id, egui::Popup::default_response_id(&resp));
                    person_menu(&resp, &p, &self.world, NameScope::World, &[], id);
                }
            });
        }

        fn click(&mut self, order: &[Uuid], at: Pos2, button: egui::PointerButton) {
            for pressed in [true, false] {
                self.frame(
                    order,
                    vec![
                        egui::Event::PointerMoved(at),
                        egui::Event::PointerButton {
                            pos: at,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        }

        fn open_first(&mut self, order: &[Uuid]) -> egui::Id {
            for _ in 0..3 {
                self.frame(order, Vec::new());
            }
            let at = self.rects[&order[0]].center();
            self.click(order, at, egui::PointerButton::Secondary);
            for _ in 0..3 {
                self.frame(order, Vec::new());
            }
            let popup = self.popups[&order[0]];
            assert!(egui::Popup::is_id_open(&self.frames.ctx, popup));
            popup
        }

        fn text_rect(&self, text: &str) -> Rect {
            self.texts.iter().find(|t| t.source == text).expect("menu text is visible").rect
        }
    }

    #[test]
    fn resident_context_menu_keeps_its_target_when_the_list_changes() {
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        for order in [vec![b, a], vec![c, a, b], vec![a]] {
            let mut h = MenuHarness::new();
            let popup = h.open_first(&[a, b]);
            let profile = h.text_rect(aurora_i18n::tr!("common-view-profile"));
            for _ in 0..3 {
                h.frame(&order, Vec::new());
            }
            assert_eq!(h.popups[&a], popup, "the popup belongs to the resident, not the row position");
            assert!(egui::Popup::is_id_open(&h.frames.ctx, popup));
            assert_eq!(
                h.text_rect(aurora_i18n::tr!("common-view-profile")),
                profile,
                "the menu stays at the right-click position"
            );
            let percent = h.text_rect("40 %");
            h.click(
                &order,
                egui::pos2(profile.left() + 12.0, percent.center().y),
                egui::PointerButton::Primary,
            );
            let requests = context::take_requests(&h.frames.ctx);
            assert!(!requests.is_empty(), "the slider sent a volume change");
            assert!(
                requests
                    .iter()
                    .all(|r| matches!(r, context::CtxAction::SetVoiceVolume(id, _) if *id == a)),
                "{requests:?}"
            );
            assert!(egui::Popup::is_id_open(&h.frames.ctx, popup));
            h.click(&order, profile.center(), egui::PointerButton::Primary);
            assert!(matches!(&context::take_requests(&h.frames.ctx)[..], [context::CtxAction::Profile(id)] if *id == a));
        }
    }

    #[test]
    fn resident_context_menu_does_not_transfer_to_a_replacement_row() {
        let [a, b] = [1, 2].map(Uuid::from_u128);
        let mut h = MenuHarness::new();
        h.open_first(&[a, b]);
        for _ in 0..3 {
            h.frame(&[b], Vec::new());
        }
        assert!(h.texts.iter().all(|t| t.source != aurora_i18n::tr!("common-view-profile")));
        assert!(context::take_requests(&h.frames.ctx).is_empty());
        h.open_first(&[b]);
        let profile = h.text_rect(aurora_i18n::tr!("common-view-profile"));
        h.click(&[b], profile.center(), egui::PointerButton::Primary);
        assert!(matches!(&context::take_requests(&h.frames.ctx)[..], [context::CtxAction::Profile(id)] if *id == b));
    }

    struct PressHarness {
        frames: crate::ui::widgets::elide_tests::Frames,
        sel: Vec<Uuid>,
        anchor: Option<Uuid>,
        sheets: usize,
        activations: usize,
        rects: Vec<Rect>,
        modifiers: egui::Modifiers,
    }

    impl PressHarness {
        fn frame(&mut self, events: Vec<egui::Event>) {
            let order = [Uuid::from_u128(1), Uuid::from_u128(2)];
            self.rects.clear();
            self.frames.run(events, |ui| {
                ui.input_mut(|i| i.modifiers = self.modifiers);
                for id in order {
                    let (rect, resp) = allocate(ui, id, Vec2::new(300.0, RICH_H));
                    self.rects.push(rect);
                    let child = Rect::from_min_max(Pos2::new(rect.right() - 30.0, rect.top()), rect.max);
                    ui.interact(child, resp.id.with("quick-action"), Sense::click());
                    let action = select(ui, &resp, &mut self.sel, &mut self.anchor, &order, id);
                    self.sheets += usize::from(action.sheet);
                    self.activations += usize::from(action.activate);
                }
            });
        }

        fn new() -> Self {
            let mut h = Self {
                frames: crate::ui::widgets::elide_tests::Frames::new(),
                sel: Vec::new(),
                anchor: None,
                sheets: 0,
                activations: 0,
                rects: Vec::new(),
                modifiers: egui::Modifiers::NONE,
            };
            h.frame(Vec::new());
            h.frame(Vec::new());
            h
        }

        fn button(&mut self, at: Pos2, button: egui::PointerButton, pressed: bool) {
            self.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button,
                    pressed,
                    modifiers: self.modifiers,
                },
            ]);
        }

        fn wait(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(Vec::new());
            }
        }
    }

    /// A greyed-out quick action (a poke cooling down) still catches the
    /// pointer: a quick double click on it never reaches the row under it
    /// (its double click opens the IM), and it stays out of the click sound
    /// (it senses drags). An enabled one clicks as before.
    #[test]
    fn a_greyed_out_quick_action_keeps_its_clicks_from_the_row() {
        let p = crate::theme::Theme::default().palette();
        let buttons = [("user-filled", "Profile"), (crate::ui::poke::ICON, "Just poked")];
        let slot = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(300.0, RICH_H));
        let (_, cells) = action_rects(slot, buttons.len(), BUTTON);
        #[derive(Default)]
        struct Seen {
            buttons: Vec<(bool, bool)>,
            row_clicks: usize,
            row_double: bool,
        }
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut frame = |events: Vec<egui::Event>, seen: &mut Seen| {
            frames.run(events, |ui| {
                // the row first, as in the lists: the strip lies over it
                let row = ui.interact(slot, ui.scope_id().with("row"), Sense::click_and_drag());
                seen.row_clicks += usize::from(row.clicked());
                seen.row_double |= row.double_clicked();
                seen.buttons = actions_if(ui, &p, slot, &buttons, "test", |i| i == 0)
                    .iter()
                    .map(|r| (r.clicked(), r.sense.senses_drag()))
                    .collect();
            });
        };
        let press = |at: Pos2, pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // the greyed-out poke, clicked twice quickly
        let mut seen = Seen::default();
        let at = cells[1].center();
        frame(vec![egui::Event::PointerMoved(at)], &mut seen);
        for _ in 0..2 {
            frame(vec![press(at, true)], &mut seen);
            frame(vec![press(at, false)], &mut seen);
        }
        assert_eq!(seen.row_clicks, 0, "the row under it gets no click");
        assert!(!seen.row_double, "nor a double click (the IM)");
        assert!(seen.buttons[1].1, "it senses drags: no click sound");
        // the enabled one still clicks, as a click-only button
        let mut seen = Seen::default();
        let at = cells[0].center();
        frame(vec![egui::Event::PointerMoved(at)], &mut seen);
        frame(vec![press(at, true)], &mut seen);
        frame(vec![press(at, false)], &mut seen);
        assert_eq!(seen.buttons[0], (true, false));
        assert_eq!(seen.row_clicks, 0);
    }

    #[test]
    fn the_hold_wash_waits_half_a_second_then_spreads_until_the_sheet_opens() {
        assert_eq!(hold_spread(0.0), 0.0);
        assert_eq!(hold_spread(HOLD_DELAY), 0.0, "nothing during the first half second");
        let mid = hold_spread(HOLD_DELAY + HOLD_SPREAD / 2.0);
        assert!(mid > 0.5 && mid < 1.0, "eased out: past half way at half time ({mid})");
        assert_eq!(hold_spread(SHEET_HOLD_SECONDS), 1.0, "it reaches the end as the sheet opens");
        assert_eq!(hold_spread(5.0), 1.0);
        let mut last = 0.0;
        for i in 0..=60 {
            let t = hold_spread(i as f64 / 50.0);
            assert!(t >= last, "it never goes back");
            last = t;
        }
    }

    #[test]
    fn contact_hold_opens_once_and_consumes_release_and_drag() {
        let mut h = PressHarness::new();
        let at = h.rects[0].center();
        h.button(at, egui::PointerButton::Primary, true);
        h.wait(20);
        assert_eq!(h.sheets, 0, "a short press does not open settings");
        // past half a second the wash spreads; settings wait for it to end
        h.wait(25);
        assert_eq!(h.sheets, 0, "settings open only once the wash has spread");
        h.wait(25);
        assert_eq!(h.sheets, 1, "settings open while the button is still down");
        assert_eq!(h.sel, vec![Uuid::from_u128(1)]);
        h.wait(60);
        assert_eq!(h.sheets, 1, "the same hold cannot reopen settings");
        assert!(!egui::DragAndDrop::has_any_payload(&h.frames.ctx), "a held sheet is not a drag");
        h.button(at, egui::PointerButton::Primary, false);
        assert_eq!(h.activations, 0, "the release cannot start an IM");
    }

    #[test]
    fn contact_hold_cancels_for_drag_child_button_and_right_click() {
        for kind in ["drag", "leave", "child", "right", "short"] {
            let mut h = PressHarness::new();
            let mut at = h.rects[0].center();
            if kind == "child" {
                at.x = h.rects[0].right() - 15.0;
            }
            let button = if kind == "right" {
                egui::PointerButton::Secondary
            } else {
                egui::PointerButton::Primary
            };
            h.button(at, button, true);
            if kind == "short" {
                h.button(at, button, false);
            } else if kind == "drag" || kind == "leave" {
                let to = if kind == "drag" {
                    at + Vec2::new(15.0, 0.0)
                } else {
                    h.rects[1].center()
                };
                h.frame(vec![egui::Event::PointerMoved(to)]);
                assert!(egui::DragAndDrop::has_payload_of_type::<crate::ui::call_invite::PersonDrag>(
                    &h.frames.ctx
                ));
                h.frame(vec![egui::Event::PointerMoved(at)]);
            }
            h.wait(40);
            assert_eq!(h.sheets, 0, "{kind} cannot open settings");
            h.button(at, button, false);
        }
    }

    #[test]
    fn a_hand_that_wobbles_a_little_still_opens_the_sheet() {
        // 52 frames at 60 per second: past egui's still-press drag time
        // (`max_click_duration`, 0.8 s), before the sheet (1.1 s)
        const PAUSE: usize = 52;
        let mut h = PressHarness::new();
        let at = h.rects[0].center();
        h.button(at, egui::PointerButton::Primary, true);
        h.wait(PAUSE);
        h.frame(vec![egui::Event::PointerMoved(at + Vec2::new(4.0, 2.0))]);
        h.wait(40);
        assert_eq!(h.sheets, 1, "a wobble within the slop keeps the hold");
        assert!(!egui::DragAndDrop::has_any_payload(&h.frames.ctx), "and it is not a drag");
        h.button(at, egui::PointerButton::Primary, false);
        // a pause then a move past the slop: the hold gives way to a drag
        let mut h = PressHarness::new();
        h.button(at, egui::PointerButton::Primary, true);
        h.wait(PAUSE);
        h.frame(vec![egui::Event::PointerMoved(at + Vec2::new(HOLD_SLOP + 1.0, 0.0))]);
        h.frame(vec![egui::Event::PointerMoved(at + Vec2::new(40.0, 0.0))]);
        assert!(
            egui::DragAndDrop::has_payload_of_type::<crate::ui::call_invite::PersonDrag>(&h.frames.ctx),
            "the resident is carried after a pause"
        );
        h.wait(40);
        assert_eq!(h.sheets, 0, "past the slop the hold is cancelled");
        h.button(at, egui::PointerButton::Primary, false);
    }

    #[test]
    fn contact_hold_preserves_modified_selection() {
        let mut h = PressHarness::new();
        h.sel = vec![Uuid::from_u128(1)];
        h.anchor = Some(Uuid::from_u128(1));
        h.modifiers = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        let at = h.rects[1].center();
        h.button(at, egui::PointerButton::Primary, true);
        h.wait(35);
        assert_eq!(h.sheets, 0);
        h.button(at, egui::PointerButton::Primary, false);
        assert_eq!(h.sel, vec![Uuid::from_u128(1), Uuid::from_u128(2)]);
        h.modifiers = egui::Modifiers::SHIFT;
        let at = h.rects[0].center();
        h.button(at, egui::PointerButton::Primary, true);
        h.wait(35);
        h.button(at, egui::PointerButton::Primary, false);
        assert_eq!(h.sheets, 0);
        assert_eq!(h.sel.len(), 2, "Shift extends the selection");
    }

    /// From the narrowest list (a floater is 220 points wide at least) to a
    /// wide one, with up to five parts of any width, folded or not: nothing
    /// of the right end overlaps, it stays in the row, the names keep their
    /// least width whenever a part shows, and every part is shown or counted.
    #[test]
    fn the_right_end_never_covers_anything() {
        let overlap = |a: &Rect, b: &Rect| a.left() < b.right() - 0.01 && b.left() < a.right() - 0.01;
        let sets: [&[f32]; 5] = [
            &[],
            &[13.0],
            &[40.0, 60.0],
            &[44.0, 52.0, 52.0, 70.0],
            &[88.0, 13.0, 13.0, 13.0, 116.0],
        ];
        for widths in sets {
            for fold in [false, true] {
                for width in (160..=640).step_by(4) {
                    let row = Rect::from_min_size(Pos2::ZERO, Vec2::new(width as f32, RICH_H));
                    let left = names_left(row);
                    let e = end(row, left, widths, 5.0, fold);
                    let mut parts = e.items.clone();
                    parts.extend(e.more.map(|(r, _)| r));
                    for (i, a) in parts.iter().enumerate() {
                        assert!(a.left() >= row.left() && a.right() <= row.right(), "{width}: {a:?} leaves the row");
                        for b in &parts[i + 1..] {
                            assert!(!overlap(a, b), "{width} {widths:?}: {a:?} over {b:?}");
                        }
                    }
                    for (r, w) in e.items.iter().zip(widths) {
                        assert!((r.width() - w).abs() < 0.01, "each part keeps its width");
                    }
                    if !parts.is_empty() {
                        assert!(e.names_right - left >= NAMES_MIN - 0.01, "{width}: the names keep their room");
                        assert!(parts.iter().all(|r| r.left() >= e.names_right), "the names stop before the parts");
                    }
                    let counted = e.items.len() + e.more.map_or(0, |(_, n)| n);
                    if fold && e.more.is_some() {
                        assert_eq!(counted, widths.len());
                    }
                    if !fold {
                        assert!(e.more.is_none());
                    }
                }
                // a usual list shows everything
                let row = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, RICH_H));
                assert_eq!(end(row, names_left(row), widths, 5.0, fold).items.len(), widths.len());
            }
        }
    }

    #[test]
    fn group_initials() {
        assert_eq!(initials("Aurora Builders"), "AB");
        assert_eq!(initials("Loups du Nord"), "LN");
        assert_eq!(initials("Marché de la Place"), "MP");
        assert_eq!(initials("club des lucioles"), "CD");
        assert_eq!(initials("  marché"), "M");
        assert_eq!(initials(""), "");
    }
}
