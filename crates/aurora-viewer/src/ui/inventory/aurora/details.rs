// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   newview/llfloaterproperties.cpp, newview/llfloaterproperties.h,
//   newview/llpreviewsound.cpp, newview/llpreviewsound.h,
//   newview/llpreviewtexture.cpp, newview/llpreviewtexture.h,
//   newview/llsidepaneliteminfo.cpp, newview/llsidepaneliteminfo.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What Aurora's inventory window says of its selection: a card at the
//! bottom of the narrow and medium widths (picture, name, type and
//! creator, your rights and the next owner's, the main actions) and the
//! details pane of the wide width, which also sets the next owner's rights
//! as the properties do (LLSidepanelItemInfo, LLFloaterProperties). The
//! main action is the one a double-click does (wear, open, teleport, play a
//! sound in world…); a sound also offers its local audition beside it.

use super::super::permissions::{Permissions, Rights};
use super::super::*;
use super::{Layout, rights, rows};
use crate::ui::{sheet, widgets};
use crate::world::appearance::Action as Wear;
use aurora_llsd::llsd_map;
use egui::{Pos2, Rect, Sense, Vec2};
use std::collections::HashMap;

/// The height of the card.
pub const STRIP: f32 = 118.0;
const BUTTON: f32 = 26.0;

/// The main action of an item: what its double-click does, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Main {
    Wear,
    TakeOff,
    Open,
    Teleport,
    Play,
    Activate(bool),
    Profile,
}

impl Main {
    fn of(inv: &Inventory, id: Uuid, facts: &Facts) -> Option<Self> {
        let original = rules::original(inv, id).and_then(|id| inv.items.get(&id))?;
        Some(match original.asset_type {
            5 | 6 | 13 if facts.worn.contains(&original.id) => {
                // a worn body part can only be replaced
                if original.asset_type == 13 {
                    return None;
                }
                Self::TakeOff
            }
            5 | 6 | 13 => Self::Wear,
            3 => Self::Teleport,
            1 => Self::Play,
            21 => Self::Activate(!facts.active_gestures.contains(&original.id)),
            2 => Self::Profile,
            _ => Self::Open,
        })
    }

    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Wear => ("hanger-2-filled", aurora_i18n::tr!("common-wear")),
            Self::TakeOff => ("hanger-2-filled", aurora_i18n::tr!("inventory-take-off")),
            Self::Open => ("folder-open-filled", aurora_i18n::tr!("common-open")),
            Self::Teleport => ("map-pin-filled", aurora_i18n::tr!("common-teleport")),
            Self::Play => ("world-filled", aurora_i18n::tr!("common-play-in-world")),
            Self::Activate(true) => ("player-play-filled", aurora_i18n::tr!("gesture-activate")),
            Self::Activate(false) => ("player-stop-filled", aurora_i18n::tr!("gesture-deactivate")),
            Self::Profile => ("user-filled", aurora_i18n::tr!("inventory-profile")),
        }
    }

    fn run(
        self,
        inv: &Inventory,
        id: Uuid,
        st: &mut InventoryUi,
        prefs: &InventoryPreferences,
        facts: &Facts,
        actions: &mut Vec<InvAction>,
    ) {
        let original = rules::original(inv, id);
        match self {
            Self::Wear | Self::TakeOff => context::double_click(inv, id, st, prefs, facts, actions),
            // LLSoundBridge::performAction("sound_play") and the double-click
            // (LLSoundBridgeAction): the sound plays in world for everyone.
            Self::Play => {
                if let Some(asset) = original
                    .and_then(|id| inv.items.get(&id))
                    .map(|it| it.asset_id)
                    .filter(|a| !a.is_nil())
                {
                    actions.push(InvAction::TriggerSound(asset));
                }
            }
            Self::Activate(on) => {
                if let Some(original) = original {
                    actions.push(InvAction::Gesture(crate::ui::gestures::Action::Active(vec![original], on)));
                }
            }
            Self::Open | Self::Teleport | Self::Profile => context::open(inv, id, st, actions),
        }
    }
}

/// The local audition beside the world playback of the main action
/// (LLPreviewSound::auditionSound, indra/newview/llpreviewsound.cpp).
fn sound_local_button(ui: &mut egui::Ui, p: &Palette, asset: Uuid, ready: bool, actions: &mut Vec<InvAction>) {
    if widgets::action_button_if(
        ui,
        p,
        "player-play-filled",
        aurora_i18n::tr!("common-play-locally"),
        widgets::ActionKind::Flat,
        Vec2::new(0.0, BUTTON),
        ready && !asset.is_nil(),
    )
    .clicked()
    {
        actions.push(InvAction::Sound(asset));
    }
}

/// "Add": an object or clothing not worn, kept with what is worn.
fn can_add(inv: &Inventory, id: Uuid, facts: &Facts, st: &InventoryUi) -> bool {
    rules::original(inv, id).and_then(|id| inv.items.get(&id)).is_some_and(|it| {
        matches!(it.asset_type, 5 | 6)
            && !(it.asset_type == 5 && it.flags & 0xff == 15)
            && !facts.worn.contains(&it.id)
            && !rules::library(inv, it.id)
            && !rules::in_type(inv, it.id, 14)
            && !facts.appearance_busy
            && st.pending.is_none()
            && facts.rlva_allows(inv, crate::world::appearance::wear_entry(inv, id, it.id), true)
    })
}

fn add(inv: &Inventory, id: Uuid, actions: &mut Vec<InvAction>) {
    if let Some(original) = rules::original(inv, id) {
        actions.push(InvAction::Appearance(Wear::WearItems {
            items: vec![crate::world::appearance::wear_entry(inv, id, original)],
            replace: false,
            point: 0,
        }));
    }
}

/// "Give": the resident picker, for the selection.
fn can_give(inv: &Inventory, ids: &[Uuid], st: &InventoryUi, facts: &Facts) -> bool {
    st.pending.is_none() && !ids.is_empty() && ids.iter().all(|id| rules::offer(inv, *id, &facts.worn).is_ok())
}

fn give(st: &mut InventoryUi, ids: Vec<Uuid>) {
    st.share_items = ids;
    // LLAvatarActions::shareWithAvatars: allow_multiple true
    st.share_picker.open(&format!("inventory_share_{}", st.ui_id), true);
}

/// The ids the actions act on: the selection, or the row shown.
fn selection(st: &InventoryUi) -> Vec<Uuid> {
    let mut ids: Vec<_> = st.selection.iter().copied().collect();
    ids.sort();
    ids
}

/// The picture of an item or folder: its thumbnail, else its type's icon.
#[allow(clippy::too_many_arguments)]
fn picture(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    id: Uuid,
    rect: Rect,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    prefs: &InventoryPreferences,
) -> egui::Response {
    let thumbnail = thumbnail::image(inv, id);
    if !thumbnail.is_nil() {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        thumbnail::picture(&mut child, p, thumbnail, rect.width().min(rect.height()), images, wanted);
        return ui.interact(rect, ui.scope_id().with(("aurora_picture", id)), Sense::click());
    }
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.panel);
    let (icon, tint) = inv.items.get(&id).map_or_else(
        || {
            let kind = inv.folders.get(&id).map_or(-1, |f| f.info.type_default);
            (
                tree::folder_icon(kind, false),
                folder_colors::tint(prefs, id).unwrap_or(p.muted_dim),
            )
        },
        |it| inventory_item_icon(inv, it, p),
    );
    let size = (rect.height() * 0.42).clamp(20.0, 44.0);
    if let Some(texture) = icons.sized(ui.ctx(), icon, size) {
        ui.painter().image(
            texture.id(),
            Rect::from_center_size(rect.center(), Vec2::splat(size)),
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    ui.interact(rect, ui.scope_id().with(("aurora_picture", id)), Sense::click())
}

/// The "more actions" button: the right-click menu of what it is about.
fn more(ui: &mut egui::Ui, p: &Palette, st: &mut InventoryUi, id: Uuid) {
    let response = widgets::action_button(ui, p, "dots-filled", "", widgets::ActionKind::Flat, Vec2::splat(BUTTON))
        .on_hover_text(aurora_i18n::tr!("inventory-more-actions"));
    if response.clicked() {
        st.row_menu = Some((id, response.rect.left_bottom()));
        st.background_menu = false;
    }
}

/// A resident and the field that shows them (`resident_scopes`).
type Resident = (Uuid, crate::world::names::NameScope);

/// The name of a resident, or "You": the stand-in where RLVa's `@shownames`
/// hides them in that field.
fn resident_name(facts: &Facts, resident: Resident) -> String {
    let (id, _) = resident;
    if id == facts.agent && !id.is_nil() {
        aurora_i18n::tr!("inventory-owner-you").to_owned()
    } else if id.is_nil() {
        aurora_i18n::tr!("ui-inventory-properties-creator-unknown-multiple").to_owned()
    } else {
        facts
            .hidden_names
            .get(&resident)
            .or_else(|| facts.names.get(&id))
            .cloned()
            .unwrap_or_else(|| aurora_i18n::tr!("common-loading-2").to_owned())
    }
}

/// A resident as a link to their profile.
fn resident_link(ui: &mut egui::Ui, p: &Palette, facts: &Facts, resident: Resident, size: f32, actions: &mut Vec<InvAction>) {
    let name = resident_name(facts, resident);
    let (id, _) = resident;
    // no resident, or one RLVa's `@shownames` hides: the stand-in opens no
    // profile (LLSidepanelItemInfo::onClickCreator / onClickOwner)
    if id.is_nil() || facts.hidden_names.contains_key(&resident) {
        ui.label(egui::RichText::new(name).size(size).color(p.muted));
        return;
    }
    let link = ui
        .add(egui::Label::new(egui::RichText::new(name).size(size).color(p.violet_light)).sense(Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if link.clicked() {
        actions.push(InvAction::Profile(id));
    }
}

/// The empty card: what selecting does.
fn nothing(ui: &mut egui::Ui, p: &Palette, rect: Rect) {
    let galley = ui.painter().layout(
        aurora_i18n::tr!("inventory-details-none").to_owned(),
        egui::FontId::proportional(12.0),
        p.muted,
        rect.width() - 24.0,
    );
    widgets::paint_ink_centered(ui.painter(), galley, rect.center(), p.muted);
}

/// The card of the selection at the bottom of the narrow and medium
/// widths.
#[allow(clippy::too_many_arguments)]
pub(super) fn strip(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), STRIP), Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
    let inner = rect.shrink(10.0);
    let ids = selection(st);
    let shown = st.selected.filter(|id| ids.len() == 1 && ids[0] == *id);
    if ids.is_empty() {
        nothing(ui, p, rect);
        return;
    }
    let picture_rect = Rect::from_min_size(inner.min, Vec2::splat(64.0));
    let text = Rect::from_min_max(Pos2::new(picture_rect.right() + 10.0, inner.top()), inner.max);
    let mut body = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .id_salt("aurora_inventory_card")
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
    let Some(id) = shown else {
        // several entries: what they are, and their actions
        if let Some(t) = icons.get("Inv_FolderClosed") {
            ui.painter().rect_filled(picture_rect, ui.visuals().window_corner_radius, p.panel);
            ui.painter().image(
                t.id(),
                Rect::from_center_size(picture_rect.center(), Vec2::splat(26.0)),
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                p.muted_dim,
            );
        }
        body.label(sheet::semibold(
            &body,
            &aurora_i18n::tr!("inventory-details-many", count = ids.len()),
            13.0,
            p.ink,
        ));
        body.add_space(16.0);
        body.horizontal(|ui| {
            if widgets::action_button_if(
                ui,
                p,
                "share",
                aurora_i18n::tr!("common-share"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, BUTTON),
                can_give(inv, &ids, st, facts),
            )
            .clicked()
            {
                give(st, ids.clone());
            }
            more(ui, p, st, ids[0]);
        });
        return;
    };
    let clicked = picture(ui, p, icons, inv, id, picture_rect, images, &mut st.wanted_images, prefs);
    if clicked.double_clicked() {
        context::double_click(inv, id, st, prefs, facts, actions);
    }
    let name = rules::name(inv, id);
    let name = if id == inv.root || id == inv.lib_root {
        folder_name(inv, id)
    } else {
        name
    };
    body.add(egui::Label::new(sheet::semibold(&body, &name, 13.0, p.ink)).truncate());
    if let Some(folder) = inv.folders.get(&id) {
        body.label(egui::RichText::new(rows::kind_name(inv, id)).size(12.0).color(p.muted));
        body.add_space(8.0);
        body.horizontal(|ui| {
            if widgets::action_button(
                ui,
                p,
                "folder-open-filled",
                aurora_i18n::tr!("common-open"),
                widgets::ActionKind::Primary,
                Vec2::new(0.0, BUTTON),
            )
            .clicked()
            {
                if st.aurora.is_some_and(|f| f.layout == Layout::Compact) {
                    st.plain.set_open(id, true);
                } else {
                    st.browse = folder.info.id;
                    set_tab(st, prefs, 0);
                }
            }
            more(ui, p, st, id);
        });
        return;
    }
    let Some(it) = inv.items.get(&id) else { return };
    let original = rules::original(inv, id).and_then(|id| inv.items.get(&id)).unwrap_or(it);
    body.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(egui::RichText::new(rows::kind_name(inv, id)).size(12.0).color(p.muted));
        ui.label(egui::RichText::new("·").size(12.0).color(p.muted_dim));
        resident_link(ui, p, facts, crate::ui::inventory::resident_scopes(original)[1], 12.0, actions);
    });
    if let Some(permissions) = Permissions::inventory(inv, id) {
        body.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("inventory-rights-you"))
                    .size(12.0)
                    .color(p.muted),
            );
            rights::label(ui, p, permissions, Rights::Mine);
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("inventory-rights-next"))
                    .size(12.0)
                    .color(p.muted),
            );
            rights::label(ui, p, permissions.with_next_owner(true), Rights::Next);
        });
    }
    body.add_space(2.0);
    body.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some(main) = Main::of(inv, id, facts) {
            let (icon, label) = main.label();
            let enabled = st.pending.is_none()
                && !(matches!(main, Main::Wear | Main::TakeOff) && (facts.appearance_busy || !facts.rlva_allows(inv, id, false)))
                && !(main == Main::Teleport && facts.landmark_blocked);
            if widgets::action_button_if(ui, p, icon, label, widgets::ActionKind::Primary, Vec2::new(0.0, BUTTON), enabled).clicked() {
                main.run(inv, id, st, prefs, facts, actions);
            }
        }
        if original.asset_type == 1 {
            sound_local_button(ui, p, original.asset_id, st.pending.is_none(), actions);
        }
        if can_add(inv, id, facts, st)
            && widgets::action_button(
                ui,
                p,
                "plus",
                aurora_i18n::tr!("common-add"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, BUTTON),
            )
            .clicked()
        {
            add(inv, id, actions);
        }
        if widgets::action_button(
            ui,
            p,
            "info-circle-filled",
            if original.asset_type == 1 {
                ""
            } else {
                aurora_i18n::tr!("common-properties")
            },
            widgets::ActionKind::Flat,
            Vec2::new(0.0, BUTTON),
        )
        .on_hover_text(aurora_i18n::tr!("common-properties"))
        .clicked()
        {
            st.property_edit = None;
            st.dialog = Some(EditDialog::Properties(id));
        }
        more(ui, p, st, id);
    });
}

/// Set the next owner's rights of `it` to `next`, as the properties save
/// them (with the group's and everyone's as they are).
fn set_next_owner(inv: &Inventory, it: &aurora_net::inventory::InvItem, next: u32, st: &mut InventoryUi, actions: &mut Vec<InvAction>) {
    let body = llsd_map! {
        "permissions" => llsd_map! {
            "next_owner_mask" => next as i32,
            "group_mask" => it.group_mask as i32,
            "everyone_mask" => it.everyone_mask as i32
        }
    };
    match rules::patch(inv, it.id, body) {
        Ok(change) => actions.push(InvAction::Edit(change)),
        Err(reason) => st.message = reason,
    }
}

/// The next owner's mask after `bit` is set `on`, with the properties'
/// rules: no copy means transfer, settings always copy.
fn next_mask(it: &aurora_net::inventory::InvItem, bit: u32, on: bool) -> u32 {
    let mut next = if on { it.next_owner_mask | bit } else { it.next_owner_mask & !bit };
    if it.asset_type == 56 {
        next |= rules::COPY;
    }
    if next & rules::COPY == 0 {
        next |= rules::TRANSFER;
    }
    next
}

/// Whether the next owner's `bit` can be changed (LLSidepanelItemInfo's
/// checks, as the properties make them).
fn next_editable(inv: &Inventory, it: &aurora_net::inventory::InvItem, bit: u32, st: &InventoryUi) -> bool {
    rules::mutable(inv, it.id)
        && !matches!(it.asset_type, 2 | 24 | 25)
        && st.pending.is_none()
        && rules::next_owner_editable(it)
        && it.base_mask & bit != 0
        && !(bit == rules::COPY && it.asset_type == 56)
        && (bit != rules::TRANSFER || it.next_owner_mask & rules::COPY != 0)
}

fn fact(ui: &mut egui::Ui, p: &Palette, label: &str, value: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.label(egui::RichText::new(label).size(12.5).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), value);
    });
}

fn heading(ui: &mut egui::Ui, p: &Palette, text: &str) {
    crate::ui::menu::section(ui, p, text);
}

/// The details pane of the wide width.
#[allow(clippy::too_many_arguments)]
pub(super) fn pane(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
) {
    let rect = ui.max_rect();
    ui.painter()
        .rect_filled(rect, ui.visuals().window_corner_radius, p.field.gamma_multiply(0.35));
    let mut column = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(12.0))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut column;
    ui.spacing_mut().item_spacing.y = 6.0;
    let ids = selection(st);
    let Some(id) = st.selected.filter(|id| ids.len() == 1 && ids[0] == *id) else {
        if ids.is_empty() {
            nothing(ui, p, rect);
        } else {
            ui.label(sheet::semibold(
                ui,
                &aurora_i18n::tr!("inventory-details-many", count = ids.len()),
                15.0,
                p.ink,
            ));
            ui.horizontal(|ui| {
                if widgets::action_button_if(
                    ui,
                    p,
                    "share",
                    aurora_i18n::tr!("common-share"),
                    widgets::ActionKind::Flat,
                    Vec2::new(0.0, 28.0),
                    can_give(inv, &ids, st, facts),
                )
                .clicked()
                {
                    give(st, ids.clone());
                }
                more(ui, p, st, ids[0]);
            });
        }
        return;
    };
    // Alt+P: what the selection holds, in place of its picture
    if prefs.preview_pane && preview(ui, p, inv, id, facts, images, &mut st.wanted_images, actions) {
        return details_below(ui, p, inv, st, prefs, facts, actions, id);
    }
    details_below_picture(ui, p, icons, inv, st, prefs, facts, images, actions, id);
}

/// How long a notecard stays selected before the preview pane asks for its
/// text: arrowing down a folder of notecards fetches only where it stops.
const PANE_TEXT_SETTLE: f64 = 0.25;

/// Whether the notecard `id` has been the one this pane previews for
/// `PANE_TEXT_SETTLE` (each pane its own: a folder window, the other side
/// of the dual panel); until then a repaint is asked for that moment.
fn settled(ui: &egui::Ui, id: Uuid) -> bool {
    let ctx = ui.ctx();
    let key = ui.scope_id().with("aurora_preview_settle");
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(key, || (id, now));
        if entry.0 != id {
            *entry = (id, now);
        }
        entry.1
    });
    let left = PANE_TEXT_SETTLE - (now - since);
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    left <= 0.0
}

/// What the preview pane shows of an item (Alt+P; Windows Explorer's
/// preview pane): a texture whole, its own image even when its item
/// carries another picture (nothing under RLVa's @viewtexture), a notecard's text when the
/// agent may read it (`preview::can_read`), a sound to play here. False
/// for anything else, which keeps its picture.
#[allow(clippy::too_many_arguments)]
fn preview(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    id: Uuid,
    facts: &Facts,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    actions: &mut Vec<InvAction>,
) -> bool {
    let Some(original) = rules::original(inv, id).and_then(|id| inv.items.get(&id)) else {
        return false;
    };
    let width = ui.available_width();
    let height = (ui.available_height() * 0.5).clamp(176.0, 420.0);
    match original.asset_type {
        0 => {
            // the texture itself, not the picture its item may carry (as
            // LLPreviewTexture shows it); the tooltips' rule otherwise
            let own = (inv.can_preview(0) && !original.asset_id.is_nil()).then_some(original.asset_id);
            let Some(asset) = own.or_else(|| super::super::hover::asset(inv, original.id)) else {
                return false;
            };
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.panel);
            wanted.insert(asset);
            match images.get(&asset) {
                Some(texture) => {
                    let size = texture.size_vec2();
                    let scale = (rect.width() / size.x.max(1.0)).min(rect.height() / size.y.max(1.0));
                    let shown = Rect::from_center_size(rect.center(), size * scale);
                    ui.painter().image(
                        texture.id(),
                        shown,
                        Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        widgets::PICTURE_TINT,
                    );
                }
                None => {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        aurora_i18n::tr!("common-loading-2"),
                        egui::FontId::proportional(13.0),
                        p.muted,
                    );
                }
            }
            true
        }
        7 => {
            let key = crate::ui::inventory::pane_key(inv, original.id, facts.god_level);
            let text = key.and_then(|key| facts.pane_texts.get(&key));
            if text.is_none() && settled(ui, original.id) {
                actions.push(InvAction::PaneText(original.id));
            }
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.panel);
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink(8.0))
                    .id_salt(("aurora_preview_text", original.id)),
            );
            match text {
                Some(PaneText::Text(text)) => {
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(&mut inner, |ui| {
                            // the embedded items' marks, one character each
                            let shown: String = text
                                .chars()
                                .map(|c| if ('\u{F0000}'..='\u{10FFFF}').contains(&c) { '•' } else { c })
                                .collect();
                            #[cfg(test)]
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(egui::Id::unique("inventory_preview_text"), shown.clone()));
                            ui.add(egui::Label::new(egui::RichText::new(shown).size(12.5).color(p.ink)).wrap());
                        });
                }
                Some(PaneText::Unavailable(reason)) => {
                    inner.label(egui::RichText::new(reason).size(12.5).color(p.muted));
                }
                _ => {
                    inner.label(egui::RichText::new(aurora_i18n::tr!("common-loading-2")).size(12.5).color(p.muted));
                }
            }
            true
        }
        1 if !original.asset_id.is_nil() => {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 120.0), Sense::hover());
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.panel);
            let button = Rect::from_center_size(rect.center(), Vec2::new(160.0, 34.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(button));
            if widgets::action_button(
                &mut child,
                p,
                "player-play-filled",
                aurora_i18n::tr!("common-play-locally"),
                widgets::ActionKind::Flat,
                button.size(),
            )
            .clicked()
            {
                actions.push(InvAction::Sound(original.asset_id));
            }
            true
        }
        _ => false,
    }
}

/// The pane under its picture: the picture first, a click changing it.
#[allow(clippy::too_many_arguments)]
fn details_below_picture(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
    id: Uuid,
) {
    let width = ui.available_width();
    let (picture_rect, _) = ui.allocate_exact_size(Vec2::new(width, 176.0), Sense::hover());
    let writable =
        st.pending.is_none() && rules::mutable(inv, id) && !inv.items.get(&id).is_some_and(|it| matches!(it.asset_type, 24 | 25));
    let response = picture(ui, p, icons, inv, id, picture_rect, images, &mut st.wanted_images, prefs);
    if writable {
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(aurora_i18n::tr!("inventory-details-picture"));
        if response.clicked() {
            st.thumbnail.open(id);
        }
    }
    details_below(ui, p, inv, st, prefs, facts, actions, id);
}

/// The pane under its picture or preview: the name, what it is, its
/// actions and facts.
#[allow(clippy::too_many_arguments)]
fn details_below(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    id: Uuid,
) {
    // The name, and its renaming.
    let name = if id == inv.root || id == inv.lib_root {
        folder_name(inv, id)
    } else {
        rules::name(inv, id)
    };
    ui.horizontal(|ui| {
        let rename = st.pending.is_none() && rules::renameable(inv, id);
        let room = ui.available_width() - if rename { 30.0 } else { 0.0 };
        ui.allocate_ui_with_layout(Vec2::new(room, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(sheet::semibold(ui, &name, 15.0, p.ink)).wrap());
        });
        if rename && widgets::icon_button(ui, p, "pencil-filled", aurora_i18n::tr!("common-rename"), true) {
            st.begin_rename(inv, id);
        }
    });
    let place = rules::parent(inv, id).map(|parent| folder_name(inv, parent));
    let mut line = rows::kind_name(inv, id);
    if let Some(place) = place {
        line = aurora_i18n::tr!("inventory-details-in", kind = line, folder = place);
    }
    ui.label(egui::RichText::new(line).size(12.5).color(p.muted));
    if inv.items.get(&id).is_some_and(|it| !matches!(it.asset_type, 2 | 24 | 25)) && rules::in_type(inv, id, 50) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(aurora_i18n::tr!("received-inbox-edit-move-out"))
                    .size(12.5)
                    .color(p.muted),
            )
            .wrap(),
        );
    }
    if let Some(folder) = inv.folders.get(&id) {
        ui.horizontal(|ui| {
            if widgets::action_button(
                ui,
                p,
                "folder-open-filled",
                aurora_i18n::tr!("common-open"),
                widgets::ActionKind::Primary,
                Vec2::new(0.0, 28.0),
            )
            .clicked()
            {
                st.browse = folder.info.id;
                set_tab(st, prefs, 0);
            }
            if can_give(inv, &[id], st, facts)
                && widgets::action_button(ui, p, "share", "", widgets::ActionKind::Flat, Vec2::splat(28.0))
                    .on_hover_text(aurora_i18n::tr!("common-share"))
                    .clicked()
            {
                give(st, vec![id]);
            }
            more(ui, p, st, id);
        });
        widgets::divider(ui, p);
        let date = rows::short_date(st.view.folder_date(id), view::now());
        if !date.is_empty() {
            // (a folder has no date of its own: its newest item's)
            fact(ui, p, aurora_i18n::tr!("inventory-details-newest-item"), |ui| {
                ui.label(egui::RichText::new(date).size(12.5).color(p.ink));
            });
        }
        return;
    }
    let Some(it) = inv.items.get(&id) else { return };
    let original = rules::original(inv, id).and_then(|id| inv.items.get(&id)).unwrap_or(it);
    // The actions.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some(main) = Main::of(inv, id, facts) {
            let (icon, label) = main.label();
            let enabled = st.pending.is_none()
                && !(matches!(main, Main::Wear | Main::TakeOff) && facts.appearance_busy)
                && !(main == Main::Teleport && facts.landmark_blocked);
            let width = if main == Main::Play {
                0.0
            } else {
                (ui.available_width() - 2.0 * (28.0 + 6.0) - if can_add(inv, id, facts, st) { 80.0 } else { 0.0 }).max(90.0)
            };
            if widgets::action_button_if(ui, p, icon, label, widgets::ActionKind::Primary, Vec2::new(width, 28.0), enabled).clicked() {
                main.run(inv, id, st, prefs, facts, actions);
            }
        }
        if original.asset_type == 1 {
            sound_local_button(ui, p, original.asset_id, st.pending.is_none(), actions);
        }
        if can_add(inv, id, facts, st)
            && widgets::action_button(
                ui,
                p,
                "",
                aurora_i18n::tr!("common-add"),
                widgets::ActionKind::Flat,
                Vec2::new(74.0, 28.0),
            )
            .clicked()
        {
            add(inv, id, actions);
        }
        if widgets::action_button_if(
            ui,
            p,
            "share",
            "",
            widgets::ActionKind::Flat,
            Vec2::splat(28.0),
            can_give(inv, &[id], st, facts),
        )
        .on_hover_text(aurora_i18n::tr!("common-share"))
        .clicked()
        {
            give(st, vec![id]);
        }
        more(ui, p, st, id);
    });
    widgets::divider(ui, p);
    // The facts.
    let [owner, creator] = crate::ui::inventory::resident_scopes(original);
    fact(ui, p, aurora_i18n::tr!("inventory-details-creator"), |ui| {
        resident_link(ui, p, facts, creator, 12.5, actions);
    });
    fact(ui, p, aurora_i18n::tr!("inventory-details-owner"), |ui| {
        let owner = resident_name(facts, owner);
        ui.label(egui::RichText::new(owner).size(12.5).color(p.ink));
    });
    fact(ui, p, aurora_i18n::tr!("inventory-details-acquired"), |ui| {
        ui.label(egui::RichText::new(properties::acquired(it.created_at)).size(12.5).color(p.ink));
    });
    if let Some(permissions) = Permissions::inventory(inv, id) {
        fact(ui, p, aurora_i18n::tr!("inventory-details-your-rights"), |ui| {
            rights::label(ui, p, permissions, Rights::Mine);
        });
    }
    widgets::divider(ui, p);
    // The next owner's rights: what a resident it is given to gets.
    heading(ui, p, aurora_i18n::tr!("inventory-details-next-owner"));
    for (bit, label) in [
        (rules::COPY, aurora_i18n::tr!("common-copy-2")),
        (rules::MODIFY, aurora_i18n::tr!("common-modify")),
        (rules::TRANSFER, aurora_i18n::tr!("common-transfer")),
    ] {
        let editable = next_editable(inv, original, bit, st) && original.id == it.id;
        ui.horizontal(|ui| {
            ui.set_min_height(22.0);
            ui.label(egui::RichText::new(label).size(12.5).color(if editable { p.ink } else { p.muted }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = original.next_owner_mask & bit != 0;
                let changed = ui.add_enabled_ui(editable, |ui| widgets::switch(ui, p, &mut on)).inner.changed();
                if changed && editable {
                    let next = next_mask(original, bit, on);
                    set_next_owner(inv, original, next, st, actions);
                }
            });
        });
    }
    if !it.desc.is_empty() {
        widgets::divider(ui, p);
        ui.label(egui::RichText::new(&it.desc).size(12.5).color(p.muted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::inventory::InvItem;

    fn item(asset_type: i32) -> InvItem {
        InvItem {
            id: Uuid::from_u128(asset_type as u128 + 100),
            asset_type,
            next_owner_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
            base_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
            ..Default::default()
        }
    }

    #[test]
    fn sound_details_offer_distinct_local_and_world_buttons_in_both_layouts() {
        for wide in [false, true] {
            let ctx = egui::Context::default();
            let mut inv = Inventory::default();
            crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
            let sound = Uuid::from_u128(8105);
            let asset = inv.items[&sound].asset_id;
            let mut st = InventoryUi {
                selected: Some(sound),
                selection: [sound].into(),
                ..Default::default()
            };
            let mut frame = |events| {
                let mut actions = vec![];
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(if wide { 300.0 } else { 440.0 }, 600.0))),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let p = crate::theme::Theme::default().palette();
                        let draw = if wide { pane } else { strip };
                        draw(
                            ui,
                            &p,
                            &Icons::default(),
                            &inv,
                            &mut st,
                            &mut InventoryPreferences::default(),
                            &Facts::default(),
                            &Default::default(),
                            &mut actions,
                        );
                    },
                );
                (headless_output(output), actions)
            };
            for _ in 0..5 {
                frame(vec![]);
            }
            for (label, local) in [
                (aurora_i18n::tr!("common-play-locally"), true),
                (aurora_i18n::tr!("common-play-in-world"), false),
            ] {
                let (output, _) = frame(vec![]);
                let pos = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.size() * 0.5),
                        _ => None,
                    })
                    .expect("sound playback label");
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(vec![egui::Event::PointerMoved(pos), button(true)]);
                let (_, actions) = frame(vec![button(false)]);
                assert!(
                    matches!(&actions[..], [InvAction::Sound(id)] if local && *id == asset)
                        || matches!(&actions[..], [InvAction::TriggerSound(id)] if !local && *id == asset)
                );
            }
        }
    }

    #[test]
    fn the_main_action_is_the_double_click_of_the_type() {
        let mut inv = Inventory::default();
        for t in [1, 2, 3, 5, 6, 7, 13, 21] {
            let it = item(t);
            inv.items.insert(it.id, it);
        }
        let id = |t: i32| Uuid::from_u128(t as u128 + 100);
        let mut facts = Facts::default();
        assert_eq!(Main::of(&inv, id(5), &facts), Some(Main::Wear));
        assert_eq!(Main::of(&inv, id(3), &facts), Some(Main::Teleport));
        assert_eq!(Main::of(&inv, id(1), &facts), Some(Main::Play));
        assert_eq!(Main::of(&inv, id(7), &facts), Some(Main::Open));
        assert_eq!(Main::of(&inv, id(2), &facts), Some(Main::Profile));
        assert_eq!(Main::of(&inv, id(21), &facts), Some(Main::Activate(true)));
        facts.worn.extend([id(6), id(13)]);
        facts.active_gestures.insert(id(21));
        assert_eq!(Main::of(&inv, id(6), &facts), Some(Main::TakeOff));
        assert_eq!(Main::of(&inv, id(13), &facts), None, "a worn body part is replaced, not taken off");
        assert_eq!(Main::of(&inv, id(21), &facts), Some(Main::Activate(false)));
    }

    #[test]
    fn marketplace_inbox_details_can_give_an_unworn_transferable_object() {
        let mut inv = Inventory::default();
        let mut facts = Facts {
            agent: Uuid::from_u128(2),
            ..Default::default()
        };
        crate::world::inventory::demo::seed(&mut inv, facts.agent);
        crate::world::inventory::demo::seed_received(&mut inv, facts.agent);
        let item = Uuid::from_u128(8_300_002);
        assert!(can_give(&inv, &[item], &InventoryUi::default(), &facts));
        facts.worn.insert(item);
        assert!(!can_give(&inv, &[item], &InventoryUi::default(), &facts));
    }

    #[test]
    fn the_next_owner_switches_keep_the_properties_rules() {
        let mut it = item(6);
        // no copy for the next owner means transfer
        let next = next_mask(&it, rules::COPY, false);
        assert_eq!(next & rules::COPY, 0);
        assert_ne!(next & rules::TRANSFER, 0);
        it.next_owner_mask = rules::MODIFY | rules::TRANSFER;
        assert_eq!(next_mask(&it, rules::MODIFY, false), rules::TRANSFER);
        // settings always copy
        let settings = item(56);
        assert_ne!(next_mask(&settings, rules::COPY, false) & rules::COPY, 0);
    }

    #[test]
    fn the_next_owner_switches_need_transfer_and_skip_cards_and_landmarks() {
        let mut inv = Inventory::default();
        let st = InventoryUi::default();
        let full = rules::COPY | rules::MODIFY | rules::TRANSFER;
        let mut object = item(6);
        object.owner_mask = full;
        let mut no_transfer = item(7);
        no_transfer.owner_mask = rules::COPY | rules::MODIFY;
        let mut landmark = item(3);
        landmark.owner_mask = full;
        landmark.inv_type = 3;
        for it in [&object, &no_transfer, &landmark] {
            inv.items.insert(it.id, it.clone());
        }
        assert!(next_editable(&inv, &object, rules::MODIFY, &st));
        assert!(
            !next_editable(&inv, &no_transfer, rules::MODIFY, &st),
            "the owner cannot transfer it"
        );
        assert!(!next_editable(&inv, &landmark, rules::MODIFY, &st));
    }
}
