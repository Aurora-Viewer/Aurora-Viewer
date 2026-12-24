// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfavoritegroups.cpp, newview/fsfavoritegroups.h
//     Copyright (C) 2025, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, group pinning)
//   newview/llagent.cpp, newview/llagent.h, llcommon/llassettype.cpp,
//   llcommon/llassettype.h, newview/llgiveinventory.cpp,
//   newview/llgiveinventory.h, newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   newview/llpanelgroupnotices.cpp, newview/llpanelgroupnotices.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Notices tab (LLPanelGroupNotices, indra/newview/llpanelgroupnotices.cpp,
//! panel_group_notices.xml, originally LGPL 2.1): the group's notices of
//! the last 14 days (GroupNoticesListRequest), the one chosen read in full
//! (GroupNoticeRequest, answered by an IM_GROUP_NOTICE_REQUESTED instant
//! message) with its attachment to save, and, with the "send notices"
//! ability, a new notice: subject, message and an inventory item that we
//! may copy and transfer (send_group_notice, LLGroupDropTarget).
//!
//! Which notices are unread is Aurora's: those that arrived since the
//! group's list was first seen and were never opened (`world/group_data.rs`).

use super::view::{self, View};
use super::{GroupAction, GroupWindow};
use crate::theme::Palette;
use crate::ui::inventory::InvDrag;
use crate::ui::place_details::Ctx;
use crate::ui::places::drag::PlaceDrag;
use crate::ui::widgets::{self, ActionKind};
use crate::world::World;
use crate::world::inventory::actions::{COPY, TRANSFER};
use aurora_i18n::UiUpper;
use aurora_net::groups::{NoticeSummary, powers};
use egui::{FontId, Pos2, Rect, Sense, Vec2};
use std::collections::BTreeSet;
use uuid::Uuid;

/// The list's width.
const LIST_W: f32 = 360.0;
/// LLAssetType::AT_LINK, AT_OBJECT.
const AT_LINK: i32 = 24;
const AT_OBJECT: i32 = 6;

/// A notice being written.
#[derive(Default, Clone)]
pub struct Compose {
    pub subject: String,
    pub message: String,
    pub item: Option<Uuid>,
    /// Why the last item dropped was refused.
    pub refused: bool,
    /// The groups this notice already went to by copy, with the group it
    /// was written in: "Tick the pinned groups" moves on to the next ones,
    /// and their rows say so. Every copy carries it, so the next batch can
    /// be ticked from any window of the last one. Gone with the draft.
    pub copied_to: BTreeSet<Uuid>,
    /// The groups ticked in the draft's "Copy to other groups" menu: gone
    /// with the draft too, so a new notice starts with none.
    pub copy_to: BTreeSet<Uuid>,
}

#[derive(Default)]
pub struct NoticesState {
    pub search: String,
    pub selected: Option<Uuid>,
    pub compose: Option<Compose>,
    /// The search of the draft's "Copy to other groups" menu.
    pub copy_filter: String,
}

/// Groups one copy opens at most: each opens a window that asks for the
/// group's members, roles and notices at once, as an opened group does.
/// Half of what the group data keeps (MAX_CACHED_GROUPS, LLGroupMgr's 20),
/// so a copy never pushes the groups already shown out; with up to 150
/// groups the user copies again for more.
pub const MAX_COPY: usize = 10;

/// The menu's search shows past this many groups.
const COPY_FILTER_FROM: usize = 8;

/// A notice may still be sent to this group by us: one of our groups,
/// with the ability (LLAgent::hasPowerInGroup(GP_NOTICES_SEND), from
/// AgentGroupDataUpdate, the same source as "New notice").
pub fn may_send(world: &World, group: Uuid) -> bool {
    !group.is_nil() && world.groups.group(&group).is_some_and(|g| g.powers & powers::NOTICES_SEND != 0)
}

/// Some other group can take a copy (the button shows), without building
/// the list: cheap every frame with 150 groups.
pub fn has_copy_target(world: &World, from: Uuid) -> bool {
    world
        .groups
        .groups
        .iter()
        .any(|g| g.id != from && !g.id.is_nil() && g.powers & powers::NOTICES_SEND != 0)
}

/// The other groups a draft may be copied to: ours where we may send
/// notices (the power that shows "New notice"), by name. Aurora's: the
/// Legacy Viewer has no copy, its users copy the text by hand into each
/// group's window.
pub fn copy_targets(world: &World, from: Uuid) -> Vec<CopyTarget> {
    let mut groups: Vec<CopyTarget> = world
        .groups
        .groups
        .iter()
        .filter(|g| g.id != from && may_send(world, g.id))
        .map(|g| CopyTarget {
            id: g.id,
            name: g.name.clone(),
            pinned: world.groups.favorites.contains(&g.id),
        })
        .collect();
    // the pinned groups first, as the group lists show them
    // (FSFavoriteGroups, `GroupChats::sorted`)
    groups.sort_by_cached_key(|t| (!t.pinned, t.name.to_lowercase(), t.id));
    groups
}

/// A group of the copy menu.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyTarget {
    pub id: Uuid,
    pub name: String,
    /// Pinned (FSFavoriteGroups): the same pins as People's group list.
    pub pinned: bool,
}

/// "Tick the pinned groups": the pinned ones this draft was not copied to
/// yet added to what is ticked, up to `MAX_COPY` in all, in the menu's
/// order, so a second click after a copy takes the next ones.
pub fn tick_pinned(targets: &[CopyTarget], ticked: &mut BTreeSet<Uuid>, copied: &BTreeSet<Uuid>) {
    for t in targets.iter().filter(|t| t.pinned && !copied.contains(&t.id)) {
        if ticked.len() >= MAX_COPY {
            break;
        }
        ticked.insert(t.id);
    }
}

/// The ticked groups in the menu's order (pinned first, then by name), so
/// that their windows open and stack as the menu listed them; `MAX_COPY`
/// at most.
pub fn copy_order(world: &World, from: Uuid, ticked: BTreeSet<Uuid>) -> Vec<Uuid> {
    copy_targets(world, from)
        .into_iter()
        .map(|t| t.id)
        .filter(|id| ticked.contains(id))
        .take(MAX_COPY)
        .collect()
}

/// The draft as another group's window gets it: subject, message, the
/// groups it already went to, and the attachment only while a notice may
/// still carry it (`attachable`, the same rule as a drop).
pub fn copied(draft: &Compose, world: &World) -> Compose {
    Compose {
        subject: draft.subject.clone(),
        message: draft.message.clone(),
        item: draft.item.and_then(|id| attachable(world, id)),
        refused: false,
        copied_to: draft.copied_to.clone(),
        copy_to: BTreeSet::new(),
    }
}

/// The tab shows with the abilities to receive or to send notices
/// (LLPanelGroupNotices::isVisibleByAgent).
pub fn visible(v: &View) -> bool {
    v.member.is_some() && v.can(powers::NOTICES_RECEIVE | powers::NOTICES_SEND)
}

/// The item behind a dragged entry (links resolved), if a group notice may
/// carry it (LLGiveInventory::isInventoryGroupGiveAcceptable: copy and
/// transfer, not a worn attachment).
pub fn attachable(world: &World, id: Uuid) -> Option<Uuid> {
    let inv = &world.inventory;
    let mut item = inv.items.get(&id)?;
    if item.asset_type == AT_LINK {
        item = inv.items.get(&item.asset_id)?;
    }
    let perms = crate::world::inventory::actions::held(inv, item);
    if perms & COPY == 0 || perms & TRANSFER == 0 {
        return None;
    }
    if item.asset_type == AT_OBJECT && world.worn_attachment_items().contains(&item.id) {
        return None;
    }
    Some(item.id)
}

fn attachment_hover(response: &egui::Response) -> Option<Uuid> {
    response
        .dnd_hover_payload::<InvDrag>()
        .map(|drag| drag.0)
        .or_else(|| response.dnd_hover_payload::<PlaceDrag>().and_then(|drag| drag.target.item()))
}

/// Take whichever supported payload is being dropped. Check its type before
/// calling `dnd_release_payload`: egui takes and downcasts the payload, so an
/// attempt with the wrong type would consume a favorite before its owner sees it.
fn attachment_release(response: &egui::Response) -> Option<Uuid> {
    if response.dnd_hover_payload::<InvDrag>().is_some() {
        response.dnd_release_payload::<InvDrag>().map(|drag| drag.0)
    } else if response.dnd_hover_payload::<PlaceDrag>().is_some() {
        response.dnd_release_payload::<PlaceDrag>().and_then(|drag| drag.target.item())
    } else {
        None
    }
}

fn apply_attachment_release(draft: &mut Compose, world: &World, response: &egui::Response) {
    if let Some(id) = attachment_release(response) {
        match attachable(world, id) {
            Some(item) => {
                draft.item = Some(item);
                draft.refused = false;
            }
            None => draft.refused = true,
        }
    }
}

/// The time of a notice: "10:42" today, "yesterday", or the day and month.
pub fn short_date(timestamp: u32, now: i64) -> String {
    let day = |secs: i64| (secs - 8 * 3600).div_euclid(86_400);
    if timestamp != 0 && day(i64::from(timestamp)) == day(now) {
        let (_, _, _, _, h, m, _) = crate::ui::land::slt_parts(i64::from(timestamp));
        return format!("{h:02}:{m:02}");
    }
    super::home::notice_date(timestamp, now)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The sender as Firestorm shows it: the legacy name, "Resident" dropped.
pub fn sender(from: &str) -> &str {
    from.strip_suffix(" Resident").unwrap_or(from)
}

/// One row of a notice list: the unread mark, the subject, the sender and
/// the attachment, the date. Shared with the Home tab.
pub fn row(ui: &mut egui::Ui, p: &Palette, n: &NoticeSummary, unread: bool, selected: bool, icon: bool, now: i64) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
    widgets::reveal_search_selection(ui, &resp, selected);
    let radius = ui.visuals().widgets.inactive.corner_radius;
    if selected {
        ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.18));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.35));
    }
    let mut x = rect.left() + 8.0;
    if unread {
        ui.painter().circle_filled(Pos2::new(x + 3.5, rect.center().y), 3.5, p.violet);
    }
    x += 7.0 + 10.0;
    if icon {
        let tile = Rect::from_min_size(Pos2::new(x, rect.center().y - 14.0), Vec2::splat(28.0));
        ui.painter().rect_filled(tile, ui.visuals().window_corner_radius, p.raised);
        if let Some(t) = crate::ui::icons::global("speakerphone") {
            ui.painter().image(
                t.id(),
                Rect::from_center_size(tile.center(), Vec2::splat(15.0)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                p.violet_light,
            );
        }
        x = tile.right() + 10.0;
    }
    let date = ui
        .painter()
        .layout_no_wrap(short_date(n.timestamp, now), FontId::proportional(11.0), p.muted_dim);
    let date_w = date.size().x;
    let at = crate::ui::widgets::row_text_origin(ui.painter(), &date, rect.right() - 8.0 - date_w, rect.center().y);
    ui.painter().galley(at, date, p.muted_dim);
    let text_w = (rect.right() - 8.0 - date_w - 10.0 - x).max(20.0);
    widgets::paint_elided(
        ui,
        &n.subject,
        Pos2::new(x, rect.center().y - 8.0),
        text_w,
        FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx())),
        p.ink,
    );
    let from = sender(&n.from);
    let sub_y = rect.center().y + 9.0;
    let from_w = ui
        .painter()
        .layout_no_wrap(from.to_owned(), FontId::proportional(11.5), p.muted)
        .size()
        .x
        .min(text_w);
    widgets::paint_elided(ui, from, Pos2::new(x, sub_y), text_w, FontId::proportional(11.5), p.muted);
    if n.has_attachment && from_w + 30.0 < text_w {
        let dot = ui.painter().layout_no_wrap(" · ".into(), FontId::proportional(11.5), p.muted);
        let dot_w = dot.size().x;
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &dot, x + from_w, sub_y);
        ui.painter().galley(at, dot, p.muted);
        if let Some(t) = crate::ui::icons::global("paperclip") {
            ui.painter().image(
                t.id(),
                Rect::from_center_size(Pos2::new(x + from_w + dot_w + 6.0, sub_y), Vec2::splat(12.0)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                p.muted,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn show(st: &mut GroupWindow, ui: &mut egui::Ui, c: &mut Ctx, v: &View, actions: &mut Vec<GroupAction>) {
    let body = Rect::from_min_max(
        ui.cursor().min + Vec2::new(4.0, 0.0),
        ui.max_rect().right_bottom() - Vec2::new(4.0, 0.0),
    );
    ui.allocate_rect(body, Sense::hover());
    // panel_group_notices.xml places the message below the list. Keep
    // Aurora's two columns only when both panes have room for their actions.
    let scale = crate::ui::fonts::scale(ui.ctx());
    let (left, right) = if body.width() < 640.0 * scale {
        let list_h = (body.height() * 0.4).min(220.0 * scale);
        let left = Rect::from_min_size(body.min, Vec2::new(body.width(), list_h));
        (left, Rect::from_min_max(Pos2::new(body.left(), left.bottom() + 12.0), body.max))
    } else {
        let list_w = LIST_W.min(body.width() * 0.45);
        let left = Rect::from_min_max(body.min, Pos2::new(body.left() + list_w, body.bottom()));
        (left, Rect::from_min_max(Pos2::new(left.right() + 12.0, body.top()), body.max))
    };
    let mut l = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    l.set_clip_rect(left.intersect(ui.clip_rect()));
    list(st, &mut l, c, v, actions);
    let mut r = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    r.set_clip_rect(right.intersect(ui.clip_rect()));
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("group_notice_view")
        .auto_shrink([false, false])
        .show(&mut r, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            if st.notices.compose.is_some() {
                compose(st, ui, c, v, actions);
            } else {
                reading(st, ui, c, v, actions);
            }
        });
}

/// The search, "New notice", "Refresh", then the notices.
fn list(st: &mut GroupWindow, ui: &mut egui::Ui, c: &mut Ctx, v: &View, actions: &mut Vec<GroupAction>) {
    let p = c.p;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let send = v.can(powers::NOTICES_SEND);
        let new_width = if send {
            widgets::action_button_fit(ui, "pencil-filled", aurora_i18n::tr!("ui-group-notices-new")) + 5.0
        } else {
            0.0
        };
        let w = ui.available_width() - new_width - 32.0;
        widgets::search_field(
            ui,
            p,
            &mut st.notices.search,
            aurora_i18n::tr!("ui-group-notices-search"),
            w.max(80.0),
        );
        if send
            && widgets::action_button(
                ui,
                p,
                "pencil-filled",
                aurora_i18n::tr!("ui-group-notices-new"),
                ActionKind::Primary,
                Vec2::new(0.0, 26.0),
            )
            .clicked()
        {
            st.notices.compose = Some(Compose::default());
        }
        // onClickRefreshNotices
        if widgets::icon_button(ui, p, "refresh", aurora_i18n::tr!("search-refresh"), v.can(powers::NOTICES_RECEIVE)) {
            actions.push(GroupAction::RefreshNotices(v.id));
        }
    });
    ui.add_space(8.0);
    let Some(list) = v.data.and_then(|d| d.notices.as_ref()) else {
        ui.label(egui::RichText::new(aurora_i18n::tr!("common-loading-2")).size(12.5).color(p.muted));
        return;
    };
    // updateSelected's selectByID failing: a choice that cannot come back
    // (the row of one sent from here, gone with Refresh, which brings the
    // grid's copy under its own id) gives way to the first notice. The list
    // arrives a packet at a time: a notice not listed yet but shown, or a
    // sent one still kept, stays chosen. The price of that: a shown notice
    // the whole list then leaves out (older than the 14 days it covers)
    // stays chosen, where updateSelected would fall back to the first.
    let gone = |id: Uuid| {
        !list.iter().any(|n| n.id == id)
            && v.data
                .is_none_or(|d| d.notice.as_ref().is_none_or(|n| n.id != id) && d.sent_notice(id).is_none())
    };
    if st.notices.selected.is_some_and(gone) {
        st.notices.selected = None;
    }
    // updateSelected: the first notice is read when nothing is chosen, not
    // one just sent from here (onClickSendMessage leaves it unselected; the
    // grid would never answer for it, #4325)
    if st.notices.selected.is_none()
        && st.notices.compose.is_none()
        && let Some(first) = list.iter().find(|n| v.data.is_none_or(|d| d.sent_notice(n.id).is_none()))
    {
        st.notices.selected = Some(first.id);
        actions.push(GroupAction::OpenNotice {
            group: v.id,
            notice: first.id,
        });
    }
    let search = st.notices.search.trim().to_lowercase();
    let shown: Vec<&NoticeSummary> = list
        .iter()
        .filter(|n| search.is_empty() || n.subject.to_lowercase().contains(&search) || n.from.to_lowercase().contains(&search))
        .collect();
    let now = now();
    let foot = 24.0;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("group_notices")
        .max_height((ui.available_height() - foot).max(60.0))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if list.is_empty() {
                // mNoNoticesStr
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("ui-group-profile-no-notices"))
                        .size(12.5)
                        .color(p.muted),
                );
            }
            for n in shown {
                let unread = !c.world.group_data.is_read(&v.id, &n.id);
                let selected = st.notices.selected == Some(n.id) && st.notices.compose.is_none();
                if row(ui, p, n, unread, selected, false, now).clicked() {
                    st.notices.selected = Some(n.id);
                    st.notices.compose = None;
                    actions.push(GroupAction::OpenNotice { group: v.id, notice: n.id });
                }
            }
        });
    ui.label(
        egui::RichText::new(aurora_i18n::tr!("ui-group-notices-kept"))
            .size(11.5)
            .color(p.muted_dim),
    );
}

/// The notice chosen, as it came: sender, date, message, attachment. One
/// sent from here, as it was sent.
fn reading(st: &mut GroupWindow, ui: &mut egui::Ui, c: &mut Ctx, v: &View, actions: &mut Vec<GroupAction>) {
    let p = c.p;
    let shown = v.data.and_then(|d| {
        let selected = st.notices.selected?;
        d.notice.as_ref().filter(|n| n.id == selected).or_else(|| d.sent_notice(selected))
    });
    let Some(n) = shown else {
        let text = if st.notices.selected.is_some() {
            aurora_i18n::tr!("common-loading-2")
        } else {
            aurora_i18n::tr!("ui-group-notices-pick")
        };
        view::card(
            ui,
            p,
            "speakerphone",
            p.muted_dim,
            aurora_i18n::tr!("ui-group-profile-notices"),
            None,
            |ui| {
                ui.label(egui::RichText::new(text).size(12.5).color(p.muted));
            },
        );
        return;
    };
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (pic, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                widgets::avatar_disc(ui, p, pic, None, sender(&n.from_name), false);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        egui::RichText::new(&n.subject)
                            .font(FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx())))
                            .color(p.ink),
                    );
                    let when = notice_when(n.timestamp, now());
                    ui.label(
                        egui::RichText::new(format!("{} · {when}", sender(&n.from_name)))
                            .size(12.0)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(8.0);
            crate::ui::chat::select::document(ui, p, n.id, &n.message, |ui, line| {
                crate::ui::chat::chat_text(ui, p, c.emoji, c.world, c.want_names, line, 13.0, p.ink, false);
            });
            if let Some((name, asset_type)) = &n.attachment {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(p.bar)
                    .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let font = FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx()));
                        let title_width = ui.painter().layout_no_wrap(name.clone(), font.clone(), p.ink).size().x;
                        let kind_width = ui
                            .painter()
                            .layout_no_wrap(asset_label(*asset_type).into(), FontId::proportional(11.5), p.muted)
                            .size()
                            .x;
                        let info_width = (25.0 + title_width.max(kind_width)).min(ui.available_width());
                        let (icon, label) = if n.saved {
                            ("check", aurora_i18n::tr!("ui-group-notices-saved"))
                        } else {
                            ("download-filled", aurora_i18n::tr!("ui-group-notices-save"))
                        };
                        let button_label = if widgets::action_button_fit(ui, icon, label) > ui.available_width() && !n.saved {
                            aurora_i18n::tr!("common-save")
                        } else {
                            label
                        };
                        // The attachment and its action are separate items of
                        // a wrapping row: neither may paint over the other.
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.allocate_ui_with_layout(
                                Vec2::new(info_width, 0.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    widgets::glyph(ui, attachment_icon(*asset_type), p.amber, 17.0);
                                    ui.vertical(|ui| {
                                        ui.set_width((info_width - 25.0).max(1.0));
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(egui::Label::new(egui::RichText::new(name).font(font).color(p.ink)).wrap());
                                        ui.add(
                                            egui::Label::new(egui::RichText::new(asset_label(*asset_type)).size(11.5).color(p.muted))
                                                .wrap(),
                                        );
                                    });
                                },
                            );
                            // one sent from here offers nothing to save
                            if !n.offered() {
                                return;
                            }
                            let height = 26.0_f32.max(ui.text_style_height(&egui::TextStyle::Body) + 8.0);
                            if widgets::action_button_if(ui, p, icon, button_label, ActionKind::Flat, Vec2::new(0.0, height), !n.saved)
                                .on_hover_text(label)
                                .clicked()
                            {
                                actions.push(GroupAction::SaveAttachment(v.id));
                            }
                        });
                    });
            }
        });
}

/// "today 10:42", "yesterday", or the date.
fn notice_when(timestamp: u32, now: i64) -> String {
    let short = short_date(timestamp, now);
    if short.contains(':') {
        format!("{} {short}", aurora_i18n::tr!("ui-chat-today").to_lowercase())
    } else {
        short
    }
}

/// The icon of an attachment by asset type (the inventory's).
pub(crate) fn attachment_icon(asset_type: u8) -> &'static str {
    match asset_type {
        0 => "photo-filled",
        1 => "volume",
        3 => "map-pin-filled",
        7 => "file-text-filled",
        10 => "code",
        20 => "run",
        21 => "hand-finger",
        _ => "package",
    }
}

/// What an attachment is, in words.
pub(crate) fn asset_label(asset_type: u8) -> &'static str {
    match asset_type {
        0 => aurora_i18n::tr!("common-texture"),
        1 => aurora_i18n::tr!("common-sound"),
        3 => aurora_i18n::tr!("common-landmark"),
        5 => aurora_i18n::tr!("common-clothing"),
        6 => aurora_i18n::tr!("common-object"),
        _ => aurora_i18n::tr!("ui-group-notices-attachment"),
    }
}

/// A new notice: subject, message, an attachment dropped from the
/// inventory; sent to every member.
fn compose(st: &mut GroupWindow, ui: &mut egui::Ui, c: &mut Ctx, v: &View, actions: &mut Vec<GroupAction>) {
    let p = c.p;
    if st.notices.compose.is_none() {
        return;
    }
    let can_copy = has_copy_target(c.world, v.id);
    let drafts = st.drafting.clone();
    let Some(draft) = st.notices.compose.as_mut() else {
        return;
    };
    // a group left or an ability lost since it was ticked is unticked
    if !draft.copy_to.is_empty() {
        draft.copy_to.retain(|id| *id != v.id && may_send(c.world, *id));
    }
    let mut cancel = false;
    let mut send = false;
    let mut copy = false;
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .stroke(egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.35)))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                widgets::glyph(ui, "pencil-filled", p.muted_dim, 13.0);
                let mut format = crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(ui.ctx()), 10.5, p.muted_dim);
                format.extra_letter_spacing = 0.4;
                let mut job = egui::text::LayoutJob::default();
                job.append(&aurora_i18n::tr!("ui-group-notices-new").ui_upper(), 0.0, format);
                ui.label(job);
            });
            widgets::restricted_text_field(ui, true, &mut draft.subject, widgets::TextPolicy::Ascii, |b, _| {
                egui::TextEdit::singleline(b)
                    .hint_text(aurora_i18n::tr!("ui-group-notices-subject"))
                    .char_limit(63)
                    .desired_width(f32::INFINITY)
            });
            let mut message = crate::ui::widgets::text_edit_output(
                ui,
                egui::TextEdit::multiline(&mut draft.message)
                    .hint_text(aurora_i18n::tr!("ui-group-notices-message"))
                    .char_limit(511)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            // spell checked, as panel_group_notices.xml
            crate::ui::spelling::field(ui, p, &mut message, &mut draft.message, false);
            // the attachment: dropped from the inventory
            let (zone, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
            let hovered = attachment_hover(&resp);
            let ok = hovered.map(|id| attachable(c.world, id).is_some());
            let stroke = match ok {
                Some(true) => p.violet_light,
                Some(false) => p.danger,
                None => p.raised,
            };
            ui.painter().rect_stroke(
                zone,
                ui.visuals().window_corner_radius,
                egui::Stroke::new(1.5, stroke),
                egui::StrokeKind::Inside,
            );
            apply_attachment_release(draft, c.world, &resp);
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(zone.shrink2(Vec2::new(9.0, 4.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            inner.spacing_mut().item_spacing.x = 6.0;
            widgets::glyph(&mut inner, "paperclip", p.muted, 14.0);
            match draft.item.and_then(|id| c.world.inventory.items.get(&id)) {
                Some(item) => {
                    inner.label(egui::RichText::new(&item.name).size(12.5).color(p.ink));
                    inner.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, p, "x", aurora_i18n::tr!("ui-group-notices-remove-attachment"), true) {
                            draft.item = None;
                        }
                    });
                }
                None => {
                    let text = if draft.refused {
                        aurora_i18n::tr!("ui-group-notices-not-attachable")
                    } else {
                        aurora_i18n::tr!("ui-group-notices-drop")
                    };
                    inner.label(
                        egui::RichText::new(text)
                            .size(12.0)
                            .color(if draft.refused { p.danger } else { p.muted_dim }),
                    );
                }
            }
            ui.horizontal(|ui| {
                // "Copy" at the far left, away from Cancel and Send
                if can_copy {
                    copy = copy_menu(
                        ui,
                        p,
                        c.world,
                        v.id,
                        &mut draft.copy_to,
                        &mut st.notices.copy_filter,
                        &drafts,
                        &draft.copied_to,
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let count = v.member_count().unwrap_or(0);
                    let label = aurora_i18n::tr!("ui-group-notices-send", count = count, shown = aurora_i18n::integer(count));
                    // MustSpecifyGroupNoticeSubject
                    // and the ability still held: a role changed since the
                    // draft opened greys Send, as it hides "New notice"
                    let ready = !draft.subject.trim().is_empty() && v.can(powers::NOTICES_SEND);
                    if widgets::action_button_if(ui, p, "send-filled", &label, ActionKind::Primary, Vec2::new(0.0, 28.0), ready).clicked() {
                        send = true;
                    }
                    if widgets::action_button(ui, p, "", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, Vec2::new(0.0, 28.0))
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        });
    if send && let Some(d) = st.notices.compose.take() {
        let item = d.item.and_then(|id| c.world.inventory.items.get(&id)).map(|it| (it.id, it.owner));
        actions.push(GroupAction::SendNotice {
            group: v.id,
            subject: d.subject,
            message: d.message,
            item,
        });
    } else if cancel {
        st.notices.compose = None;
    } else if copy && let Some(d) = st.notices.compose.as_mut() {
        let groups = copy_order(c.world, v.id, std::mem::take(&mut d.copy_to));
        if !groups.is_empty() {
            // the group written in, and this batch: a window of the batch
            // ticks the next pinned groups, not these again
            d.copied_to.insert(v.id);
            d.copied_to.extend(groups.iter().copied());
            actions.push(GroupAction::CopyNotice {
                draft: copied(d, c.world),
                groups,
            });
        }
    }
}

/// "Copy to other groups": the groups we may send notices to, ticked in a
/// menu that stays open (up to `MAX_COPY`), then copied at once. Each gets
/// its own window on a new notice with the draft, sent from there with its
/// own "Send". The list is built only while the menu is open; the pinned
/// groups (pinned in People or a group's menu) come first, under their
/// heading, and can be ticked at once, those not copied to yet. True when
/// the copy was asked.
#[allow(clippy::too_many_arguments)]
fn copy_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    from: Uuid,
    ticked: &mut BTreeSet<Uuid>,
    filter: &mut String,
    drafts: &BTreeSet<Uuid>,
    copied: &BTreeSet<Uuid>,
) -> bool {
    let button = widgets::action_button(
        ui,
        p,
        "copy-filled",
        aurora_i18n::tr!("common-copy-2"),
        ActionKind::Flat,
        Vec2::new(0.0, 28.0),
    )
    .on_hover_text(aurora_i18n::tr!("ui-group-notices-copy-tip"));
    let mut copy = false;
    let open = crate::ui::menu::dropdown(&button, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        let targets = copy_targets(world, from);
        crate::ui::menu::section(ui, p, aurora_i18n::tr!("ui-group-notices-copy-to"));
        if targets.len() > COPY_FILTER_FROM {
            widgets::search_field(ui, p, filter, aurora_i18n::tr!("ui-group-notices-search"), 240.0);
        }
        let pinned = targets.iter().filter(|t| t.pinned).count();
        if pinned > 0 {
            let room = MAX_COPY.saturating_sub(ticked.len());
            let all = targets
                .iter()
                .filter(|t| t.pinned && !copied.contains(&t.id))
                .all(|t| ticked.contains(&t.id));
            // the menu stays open: "Copy to N groups" is still to click
            if crate::ui::menu::item_stays(
                ui,
                p,
                "pinned-filled",
                aurora_i18n::tr!("ui-group-notices-copy-tick-pinned"),
                room > 0 && !all,
            ) {
                tick_pinned(&targets, ticked, copied);
            }
        }
        // the menu stays open: other groups are then ticked by hand
        if crate::ui::menu::item_stays(
            ui,
            p,
            "deselect",
            aurora_i18n::tr!("ui-group-notices-copy-clear"),
            !ticked.is_empty(),
        ) {
            ticked.clear();
        }
        let needle = filter.trim().to_lowercase();
        let full = ticked.len() >= MAX_COPY;
        crate::ui::scroll_area::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            let mut heading = None;
            for t in &targets {
                if !needle.is_empty() && !t.name.to_lowercase().contains(&needle) {
                    continue;
                }
                // "Pinned", then the others, as People's group list
                if pinned > 0 && heading != Some(t.pinned) {
                    heading = Some(t.pinned);
                    let title = if t.pinned {
                        aurora_i18n::tr!("people-groups-pinned")
                    } else {
                        aurora_i18n::tr!("ui-group-notices-copy-others")
                    };
                    crate::ui::menu::section(ui, p, title);
                }
                let mut on = ticked.contains(&t.id);
                // a group this notice went to says so, its window holding
                // the copy or not: "replaces" is for a notice of its own
                let label = if copied.contains(&t.id) {
                    aurora_i18n::tr!("ui-group-notices-copy-copied", group = t.name.clone())
                } else if drafts.contains(&t.id) {
                    aurora_i18n::tr!("ui-group-notices-copy-replaces", group = t.name.clone())
                } else {
                    t.name.clone()
                };
                let enabled = on || !full;
                if crate::ui::menu::toggle_if(ui, p, "users-group", &label, &mut on, enabled) {
                    if on {
                        ticked.insert(t.id);
                    } else {
                        ticked.remove(&t.id);
                    }
                }
            }
        });
        if full {
            let text = aurora_i18n::tr!("ui-group-notices-copy-limit", count = MAX_COPY as i64);
            crate::ui::menu::info(ui, p, "info-circle-filled", &text);
        }
        crate::ui::menu::separator(ui, p);
        let n = ticked.len();
        let label = aurora_i18n::tr!("ui-group-notices-copy-do", count = n, shown = aurora_i18n::integer(n as i64));
        if crate::ui::menu::item_if(ui, p, "copy-filled", &label, n > 0) {
            copy = true;
        }
    });
    if !open {
        filter.clear();
    }
    copy
}

#[cfg(test)]
mod attachment_drag_tests {
    use super::*;
    use crate::ui::places::drag::{PlaceDrag, Target};
    use crate::world::inventory::actions::{COPY, TRANSFER};
    use aurora_net::inventory::InvItem;
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, Sense, Vec2};
    use std::sync::Arc;

    fn drop_place_drag(world: &World, payload: PlaceDrag) -> Compose {
        let ctx = egui::Context::default();
        let mut center = Pos2::ZERO;
        let mut draft = Compose::default();
        let make_input = |events| RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 160.0))),
            events,
            ..Default::default()
        };
        let draw = |ui: &mut egui::Ui, draft: &mut Compose, center: &mut Pos2| {
            let (zone, response) = ui.allocate_exact_size(Vec2::new(120.0, 36.0), Sense::hover());
            *center = zone.center();
            apply_attachment_release(draft, world, &response);
        };

        // a fresh context's first frame uploads the font atlas: clear each
        // frame's texture delta, or its drop asserts with debug assertions on
        let mut output = ctx.run_ui(make_input(vec![]), |ui| draw(ui, &mut draft, &mut center));
        output.textures_delta.clear();
        let pos = center;
        let mut output = ctx.run_ui(
            make_input(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]),
            |ui| draw(ui, &mut draft, &mut center),
        );
        output.textures_delta.clear();
        egui::DragAndDrop::set_payload(&ctx, payload);
        let mut output = ctx.run_ui(
            make_input(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ]),
            |ui| draw(ui, &mut draft, &mut center),
        );
        output.textures_delta.clear();
        assert!(
            egui::DragAndDrop::payload::<PlaceDrag>(&ctx).is_none(),
            "the favorite drag is consumed by the notice drop"
        );
        draft
    }

    fn landmark_world(transfer: bool) -> (World, Uuid, Uuid) {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let landmark = Uuid::from_u128(0x2556);
        let link = Uuid::from_u128(0x2557);
        world.agent_id = Uuid::from_u128(0x2555);
        world.inventory.owner = world.agent_id;
        world.inventory.add_items(vec![
            InvItem {
                id: landmark,
                name: "Landmark attachment".into(),
                asset_type: 3,
                inv_type: 3,
                owner: world.agent_id,
                owner_mask: COPY | if transfer { TRANSFER } else { 0 },
                ..Default::default()
            },
            InvItem {
                id: link,
                name: "Favorite link".into(),
                asset_id: landmark,
                asset_type: 24,
                inv_type: 3,
                owner: world.agent_id,
                ..Default::default()
            },
        ]);
        (world, landmark, link)
    }

    #[test]
    fn dropping_a_favorites_landmark_link_adds_the_original_attachment() {
        let (world, landmark, link) = landmark_world(true);
        let draft = drop_place_drag(
            &world,
            PlaceDrag {
                target: Target::Landmark(link),
                favorite: Some(link),
                name: "Favorite landmark".into(),
                thumbnail: None,
            },
        );
        assert_eq!(draft.item, Some(landmark));
        assert!(!draft.refused);
    }

    #[test]
    fn dropping_a_non_transferable_favorites_landmark_is_refused() {
        let (world, _, link) = landmark_world(false);
        let draft = drop_place_drag(
            &world,
            PlaceDrag {
                target: Target::Landmark(link),
                favorite: Some(link),
                name: "Favorite landmark".into(),
                thumbnail: None,
            },
        );
        assert_eq!(draft.item, None);
        assert!(draft.refused);
    }
}
