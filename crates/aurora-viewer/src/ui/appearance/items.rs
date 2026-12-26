// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   newview/llinventorybridge.cpp, newview/llinventoryfunctions.cpp,
//   newview/lloutfitslist.cpp, newview/lloutfitslist.h,
//   newview/llpanelwearing.cpp, newview/llpanelwearing.h,
//   newview/llsidepaneliteminfo.cpp, newview/llsidepaneliteminfo.h,
//   newview/llviewerattachmenu.cpp, newview/llviewerattachmenu.h,
//   newview/llwearableitemslist.cpp, newview/llwearableitemslist.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by AmyLynnLaville (FS:Amy, favorite wearables folders) and
//     Kitty Barnett (SL:KB, take off or detach entry)
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvlocks.cpp, newview/rlvlocks.h
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLWearableItemsList::ContextMenu and LLViewerAttachMenu::populateMenus
//! (indra/newview/llwearableitemslist.cpp / llviewerattachmenu.cpp, LGPL 2.1).

use super::{Action, AppearanceUi, model};
use crate::world::names::NameScope;
use crate::{
    theme::Palette,
    ui::{menu, widgets},
    world::World,
};
use aurora_net::inventory::InvItem;
use egui::{RichText, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// LLWearableItemTypeNameComparator (indra/newview/llwearableitemslist.cpp)
/// in E_SORT_BY_TYPE_LAYER, the order of every Legacy Viewer outfit list:
/// group wearable types, then each clothing type's layers furthest from the
/// body first, as worn; others by name. Keep all system wearables
/// above attachments, including body parts, as requested in #1356.
pub(super) fn sort_links(inv: &crate::world::inventory::Inventory, links: &mut [aurora_net::outfits::OutfitLink]) {
    links.sort_by_cached_key(|link| {
        let (group, kind) = match inv.items.get(&link.target).filter(|_| !link.folder) {
            Some(it) if it.asset_type == 13 => (0, it.flags & 0xff),
            Some(it) if it.asset_type == 5 => (1, it.flags & 0xff),
            Some(it) if it.asset_type == 6 => (2, 0),
            Some(_) => (3, 0),
            None => (4, 0),
        };
        let layer = (group == 1).then(|| model::layer_rank(link, kind).0);
        (group, kind, layer, link.name.to_lowercase(), link.target)
    });
    super::layers::furthest_first(inv, links);
}

/// LLPanelWearableOutfitItem::updateItem: clothing follows the confirmed COF;
/// objects are worn when the simulator reports them attached to our avatar.
pub(crate) fn worn_items(world: &World) -> HashSet<Uuid> {
    let mut worn = world.worn_attachment_items();
    if let Some(cof) = model::cof(&world.inventory) {
        worn.extend(
            model::folder_links(&world.inventory, cof)
                .into_iter()
                .filter(|link| !link.folder && world.inventory.items.get(&link.target).is_some_and(|it| it.asset_type != 6))
                .map(|link| link.target),
        );
    }
    worn
}

/// LLAppearanceMgr::getCanRemoveOutfit (Second Life viewer,
/// llappearancemgr.cpp) with Firestorm's RlvFolderLocks::canRemoveFolder: an
/// old-style outfit holds originals, so its Delete is refused while one of
/// them is worn, an attachment worn before its COF link included, or is an
/// active gesture (get_is_item_worn, llinventoryfunctions.cpp), or while RLVa
/// locks the folder. Outfit folders hold links, which are always removable.
pub(crate) fn outfit_delete_refused(world: &World, id: Uuid) -> bool {
    let inv = &world.inventory;
    if !crate::world::outfit_folders::old_style_outfit(inv, id) {
        return false;
    }
    let worn = worn_items(world);
    !world.rlva_outfit_removable(id)
        || model::folder_originals(inv, id).any(|item| worn.contains(&item) || world.active_gestures.contains(&item))
}

/// LLObjectBridge::getLabelSuffix (llinventorybridge.cpp, LGPL 2.1): use
/// the simulator's current attachment point, never the item's saved flags.
pub(crate) fn worn_labels(world: &World) -> HashMap<Uuid, String> {
    worn_labels_for(world, &worn_items(world))
}

pub(crate) fn worn_labels_for(world: &World, worn: &HashSet<Uuid>) -> HashMap<Uuid, String> {
    let mut labels: HashMap<_, _> = worn
        .iter()
        .copied()
        .map(|id| (id, aurora_i18n::tr!("common-worn").into()))
        .collect();
    for (id, point) in world.worn_attachment_points() {
        let Some(label) = labels.get_mut(&id) else { continue };
        let name = world
            .avatar_lib
            .attach_names
            .get(&point)
            .map(|name| point_name(name).to_owned())
            .unwrap_or_else(|| aurora_i18n::tr!("attachment-point", point = point));
        let hud = world.avatar_lib.attach_points.get(&point).is_some_and(|ap| ap.hud);
        *label = aurora_i18n::tr!(
            "ui-appearance-items-worn-on",
            value0 = (if hud { "HUD : " } else { "" }).to_string(),
            name = name.to_string()
        );
    }
    labels
}

/// Keep modifier clicks for selection, including a fast Ctrl/Shift-click.
pub(super) fn double_clicked(response: &egui::Response) -> bool {
    response.double_clicked_by(egui::PointerButton::Primary) && !response.ctx.input(|i| i.modifiers.any())
}

/// LLOutfitsList::onDoubleClick / LLPanelWearing::onDoubleClick
/// (lloutfitslist.cpp, llpanelwearing.cpp): add beside the worn items,
/// remove a worn item, and only replace body parts. Act on the clicked row
/// alone, independently of the inventory's Add/Replace preferences.
pub(super) fn double_click(
    response: &egui::Response,
    world: &World,
    it: &InvItem,
    worn: bool,
    outfit: Option<Uuid>,
    actions: &mut Vec<Action>,
) {
    if double_clicked(response)
        && let Some(action) = wear_toggle(world, it, worn, outfit)
    {
        actions.push(action);
    }
}

/// What a double-click on `it` does (`double_click`), when RLVa allows it:
/// None for what cannot be worn, a worn body part, or a lock. Also the
/// Favorite Wearables rows' Wear / Take off button.
pub(super) fn wear_toggle(world: &World, it: &InvItem, worn: bool, outfit: Option<Uuid>) -> Option<Action> {
    if !matches!(it.asset_type, 5 | 6 | 13) {
        return None;
    }
    let locks = world.rlva_wear_locks();
    if worn {
        (it.asset_type != 13 && locks.can_remove(it.id)).then_some(Action::Remove(it.id))
    } else {
        let replace = it.asset_type == 13;
        let entry = outfit.map_or(it.id, |folder| outfit_wear_entry(&world.inventory, folder, it.id));
        let allowed = locks.wear(&world.inventory, entry, 0);
        (if replace { allowed.replace } else { allowed.add }).then_some(Action::WearItem {
            item: entry,
            replace,
            point: 0,
        })
    }
}

/// Outfit lists display originals. Find the link in the clicked outfit,
/// using the same last occurrence as folder_links when it holds duplicates.
pub(super) fn outfit_wear_entry(inv: &crate::world::inventory::Inventory, folder: Uuid, target: Uuid) -> Uuid {
    if !inv.items.get(&target).is_some_and(|it| it.asset_type == 5) {
        return target;
    }
    inv.folders
        .get(&folder)
        .and_then(|f| {
            f.items
                .iter()
                .rev()
                .filter_map(|id| inv.items.get(id))
                .find(|it| it.parent == folder && it.asset_type == 24 && it.asset_id == target)
        })
        .map_or(target, |it| it.id)
}

/// The list a row's menu is opened in: an outfit of My Outfits, which
/// offers Delete from outfit, or the Favorite Wearables window, which offers
/// Assign to Folder with the favorites' subfolders instead (is_outfit_menu
/// and is_wearable_favorite of LLWearableItemsList::ContextMenu::updateItemsVisibility).
pub(super) enum List<'a> {
    Outfit(Uuid),
    Favorites(&'a [(Uuid, String)]),
}

/// The menu of an outfit's item row `it`, acting on `selected` (the row
/// alone, or the selection it is part of). As updateItemsVisibility does,
/// Wear, Add, Attach to, Take off / Detach, the favorites and Delete from
/// outfit act on every selected item; Edit, Touch, the profile and Show
/// original need one. Unlike it, a selection of worn and unworn items
/// offers to wear the unworn ones and take off the worn ones, instead of
/// neither.
#[allow(clippy::too_many_arguments)]
pub(super) fn context_menu(
    response: &egui::Response,
    p: &Palette,
    world: &World,
    st: &mut AppearanceUi,
    list: List<'_>,
    it: &InvItem,
    selected: &[Uuid],
    actions: &mut Vec<Action>,
) {
    menu::context_menu(response, p, |ui| {
        let worn_set = worn_items(world);
        let items: Vec<&InvItem> = selected.iter().filter_map(|id| world.inventory.items.get(id)).collect();
        let single = items.len() <= 1;
        let (worn, unworn): (Vec<&InvItem>, Vec<&InvItem>) = items.iter().partition(|it| worn_set.contains(&it.id));
        let wearable: Vec<Uuid> = unworn
            .iter()
            .filter(|it| matches!(it.asset_type, 5 | 6 | 13))
            .map(|it| it.id)
            .collect();
        // RLVa greys what a lock forbids, as LLWearableItemsList::ContextMenu
        // does with ERlvWearMask (llwearableitemslist.cpp): enabled when a
        // lock lets one of the items through; the outgoing COF update drops
        // the others (World::rlva_prepare_outfit).
        let locks = world.rlva_wear_locks();
        if !wearable.is_empty() {
            let entry = |id| match list {
                List::Outfit(folder) => outfit_wear_entry(&world.inventory, folder, id),
                List::Favorites(_) => id,
            };
            let wear = |id: &Uuid| locks.wear(&world.inventory, entry(*id), 0);
            if menu::item_if(
                ui,
                p,
                "shirt-filled",
                aurora_i18n::tr!("common-wear"),
                wearable.iter().any(|id| wear(id).replace),
            ) {
                actions.push(wear_action(wearable.iter().copied().map(entry).collect(), true, 0));
            }
            let addable: Vec<Uuid> = wearable
                .iter()
                .filter(|id| world.inventory.items.get(id).is_some_and(|it| it.asset_type != 13))
                .copied()
                .collect();
            if !addable.is_empty() && menu::item_if(ui, p, "plus", aurora_i18n::tr!("common-add"), addable.iter().any(|id| wear(id).add)) {
                actions.push(wear_action(addable.into_iter().map(entry).collect(), false, 0));
            }
            // the attach menus when the selection is only unworn objects
            if unworn.iter().all(|it| it.asset_type == 6) {
                attach_menu(ui, p, world, &locks, &wearable, false, actions);
                attach_menu(ui, p, world, &locks, &wearable, true, actions);
            }
        }
        // Touch and Edit when every selected item is worn (n_worn ==
        // n_items), greyed for several
        if !items.is_empty() && worn.len() == items.len() {
            worn_touch_edit_menu(ui, p, world, &items);
        }
        remove_item(ui, p, &worn, &locks, aurora_i18n::tr!("ui-appearance-items-remove"), actions);
        if menu::item_if(
            ui,
            p,
            "info-circle-filled",
            aurora_i18n::tr!("ui-appearance-items-object-profile"),
            single,
        ) {
            st.profile_item = Some(it.id);
        }
        menu::separator(ui, p);
        favorites_menu(ui, p, st, &items, actions);
        // gestures are activated, not worn (the inventory's Activate /
        // Deactivate entry)
        let gestures: Vec<Uuid> = items.iter().filter(|it| it.asset_type == 21).map(|it| it.id).collect();
        if matches!(list, List::Favorites(_)) && !gestures.is_empty() {
            let active = gestures.iter().all(|id| world.active_gestures.contains(id));
            let label = if active {
                aurora_i18n::tr!("gesture-deactivate")
            } else {
                aurora_i18n::tr!("gesture-activate")
            };
            if menu::item(ui, p, "player-play-filled", label) {
                actions.push(Action::Gesture(gestures, !active));
            }
        }
        if let List::Favorites(folders) = list {
            assign_menu(ui, p, world, folders, &items, actions);
        }
        if menu::item_if(
            ui,
            p,
            "external-link-filled",
            aurora_i18n::tr!("ui-appearance-items-show-original"),
            single && !world.rlva.has("showinv"),
        ) {
            actions.push(Action::ShowOriginal(it.id));
        }
        if let List::Outfit(folder) = list
            && menu::item_if(
                ui,
                p,
                "trash-filled",
                aurora_i18n::tr!("ui-appearance-items-remove-from-outfit"),
                st.pending.is_none(),
            )
        {
            actions.push(Action::DeleteFromOutfit {
                folder,
                items: items.iter().map(|it| it.id).collect(),
            });
        }
    });
}

/// Touch and Edit of the worn `items`. Port of
/// LLWearingContextMenu::updateMenuItemsVisibility
/// (indra/newview/llpanelwearing.cpp) and of the touch and edit entries of
/// LLWearableItemsList::ContextMenu::updateItemsVisibility
/// (indra/newview/llwearableitemslist.cpp), originally LGPL 2.1: Touch is
/// shown for attachments alone, Edit for any selection with an attachment,
/// clothing or a body part. Both act on one item: with several selected they
/// stay in the menu, greyed, as there. Touch needs an attachment that handles
/// touches (enable_attachment_touch), Edit [`worn_editable`].
pub(super) fn worn_touch_edit_menu(ui: &mut egui::Ui, p: &Palette, world: &World, items: &[&InvItem]) {
    let single = match items {
        [] => return,
        [it] => Some(*it),
        _ => None,
    };
    if items.iter().all(|it| it.asset_type == 6) {
        let touch = single.filter(|it| world.touchable_attachment_items().contains(&it.id));
        if menu::item_if(ui, p, "click-filled", aurora_i18n::tr!("ui-context-touch"), touch.is_some())
            && let Some(it) = touch
        {
            crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::TouchWorn(it.id));
        }
    }
    if items.iter().any(|it| matches!(it.asset_type, 5 | 6 | 13)) {
        let edit = single.filter(|it| worn_editable(world, it));
        if menu::item_if(ui, p, "pencil-filled", aurora_i18n::tr!("common-edit"), edit.is_some())
            && let Some(it) = edit
        {
            crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::EditWorn(it.id));
        }
    }
}

/// Whether Edit may open worn item `it`: get_is_item_editable
/// (indra/newview/llinventoryfunctions.cpp, originally LGPL 2.1). An
/// attachment must be on the avatar and allowed by RlvActions::canEdit
/// (`@edit`, `@editattach`, `@editobj:<id>`); clothing and body parts need
/// the modify right (LLAgentWearables::isWearableModifiable), the rule of the
/// wearable editor's `can_modify`.
pub(super) fn worn_editable(world: &World, it: &InvItem) -> bool {
    use crate::world::inventory::actions;
    match it.asset_type {
        6 => world.worn_attachment(&it.id).is_some_and(|i| world.rlva_can_edit(i)),
        5 | 13 => actions::agent_mask(it, world.agent_id) & actions::MODIFY != 0,
        _ => false,
    }
}

/// Shared Add to / Remove from Favorites entries for worn and outfit rows.
pub(super) fn favorites_menu(ui: &mut egui::Ui, p: &Palette, st: &AppearanceUi, items: &[&InvItem], actions: &mut Vec<Action>) {
    for favorite in [false, true] {
        let ids: Vec<Uuid> = items
            .iter()
            .filter(|it| it.favorite == favorite && !st.favorite_pending.contains(&it.id))
            .map(|it| it.id)
            .collect();
        let shown = items.iter().any(|it| it.favorite == favorite);
        let label = if favorite {
            aurora_i18n::tr!("common-remove-from-favorites")
        } else {
            aurora_i18n::tr!("common-add-to-favorites")
        };
        if shown && menu::item_if(ui, p, "star-filled", label, !ids.is_empty()) {
            actions.extend(ids.into_iter().map(Action::Favorite));
        }
    }
}

/// Assign to Folder: the favorites' subfolders, by name
/// (populate_assign_to_folder_menu); one links the selected originals it
/// does not hold yet (assign_to_favorite_folder).
fn assign_menu(ui: &mut egui::Ui, p: &Palette, world: &World, folders: &[(Uuid, String)], items: &[&InvItem], actions: &mut Vec<Action>) {
    use crate::world::wearable_favorites as favorites;
    let label = aurora_i18n::tr!("wearable-favorites-assign");
    menu::submenu(ui, p, "folder-filled", label, !folders.is_empty(), |ui| {
        for (id, name) in folders {
            if menu::item(ui, p, "folder-filled", name) {
                let ids: Vec<Uuid> = items.iter().map(|it| it.id).collect();
                let targets = favorites::droppable(&world.inventory, &ids, *id);
                if let Some(change) = favorites::link(&world.inventory, &targets, *id) {
                    actions.push(Action::Folders(change));
                }
            }
        }
    });
}

/// One item stays the single-item action; several go in one COF update.
fn wear_action(mut items: Vec<Uuid>, replace: bool, point: u8) -> Action {
    if items.len() == 1 {
        Action::WearItem {
            item: items.remove(0),
            replace,
            point,
        }
    } else {
        Action::WearItems { items, replace, point }
    }
}

/// Take off / Detach of the worn `items`, body parts left out (they are
/// only replaced), labelled as the take_off, detach and take_off_or_detach
/// entries of LLWearingContextMenu (llpanelwearing.cpp): `clothing` for
/// clothing alone, Detach for objects alone, both names for a mix. RLVa
/// greys it when every item is locked on; only the unlocked ones are sent,
/// in one COF update (LLAppearanceMgr::removeItemsFromAvatar).
pub(super) fn remove_item(
    ui: &mut egui::Ui,
    p: &Palette,
    items: &[&InvItem],
    locks: &crate::world::rlva::WearLocks,
    clothing: &str,
    actions: &mut Vec<Action>,
) {
    let items: Vec<&&InvItem> = items.iter().filter(|it| it.asset_type != 13).collect();
    if items.is_empty() {
        return;
    }
    let objects = items.iter().any(|it| it.asset_type == 6);
    let label = match (objects, items.iter().any(|it| it.asset_type != 6)) {
        (true, true) => aurora_i18n::tr!("inventory-menu-editor-detach"),
        (true, false) => aurora_i18n::tr!("common-detach"),
        _ => clothing,
    };
    let mut unlocked: Vec<Uuid> = items.iter().map(|it| it.id).filter(|id| locks.can_remove(*id)).collect();
    if menu::item_if(ui, p, "circle-x-filled", label, !unlocked.is_empty()) {
        actions.push(if unlocked.len() == 1 {
            Action::Remove(unlocked.remove(0))
        } else {
            Action::RemoveItems(unlocked)
        });
    }
}

fn attach_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    locks: &crate::world::rlva::WearLocks,
    items: &[Uuid],
    hud: bool,
    actions: &mut Vec<Action>,
) {
    let mut points: Vec<_> = world.avatar_lib.attach_points.iter().filter(|(_, ap)| ap.hud == hud).collect();
    points.sort_by_cached_key(|(id, _)| {
        world
            .avatar_lib
            .attach_names
            .get(id)
            .map(|name| point_name(name).to_lowercase())
            .unwrap_or_default()
    });
    menu::submenu(
        ui,
        p,
        if hud { "device-desktop-filled" } else { "man-filled" },
        if hud {
            aurora_i18n::tr!("common-attach-to-hud")
        } else {
            aurora_i18n::tr!("common-attach-to")
        },
        !points.is_empty(),
        |ui| {
            crate::ui::scroll_area::ScrollArea::vertical().max_height(500.0).show(ui, |ui| {
                for (id, _) in points {
                    let name = world
                        .avatar_lib
                        .attach_names
                        .get(id)
                        .map(String::as_str)
                        .unwrap_or(aurora_i18n::tr!("common-attachment"));
                    let name = point_name(name);
                    let label = if hud { name.to_owned() } else { format!("{name} ({id})") };
                    let open = items.iter().any(|item| locks.wear(&world.inventory, *item, *id).add);
                    if menu::item_if(ui, p, if hud { "device-desktop-filled" } else { "man-filled" }, &label, open) {
                        // Firestorm's Attach To always adds, even on an occupied point.
                        actions.push(wear_action(items.to_vec(), false, *id));
                    }
                }
            });
        },
    );
}

pub(crate) fn point_name(name: &str) -> &str {
    match name {
        "Chest" => aurora_i18n::tr!("ui-appearance-items-chest-2"),
        "Skull" => aurora_i18n::tr!("ui-appearance-items-skull"),
        "Left Shoulder" => aurora_i18n::tr!("ui-appearance-items-left-shoulder-2"),
        "Right Shoulder" => aurora_i18n::tr!("ui-appearance-items-right-shoulder-2"),
        "Left Hand" => aurora_i18n::tr!("ui-appearance-items-left-hand-2"),
        "Right Hand" => aurora_i18n::tr!("ui-appearance-items-right-hand"),
        "Left Foot" => aurora_i18n::tr!("ui-appearance-items-left-foot-2"),
        "Right Foot" => aurora_i18n::tr!("ui-appearance-items-right-foot"),
        "Spine" => aurora_i18n::tr!("ui-appearance-items-spine"),
        "Pelvis" => aurora_i18n::tr!("ui-appearance-items-pelvis"),
        "Mouth" => aurora_i18n::tr!("ui-appearance-items-mouth"),
        "Chin" => aurora_i18n::tr!("ui-appearance-items-chin-2"),
        "Left Ear" => aurora_i18n::tr!("ui-appearance-items-left-ear-2"),
        "Right Ear" => aurora_i18n::tr!("ui-appearance-items-right-ear"),
        "Left Eyeball" => aurora_i18n::tr!("ui-appearance-items-left-eyeball"),
        "Right Eyeball" => aurora_i18n::tr!("ui-appearance-items-right-eyeball"),
        "Nose" => aurora_i18n::tr!("ui-appearance-items-nose"),
        "R Upper Arm" => aurora_i18n::tr!("ui-appearance-items-right-upper-arm"),
        "R Forearm" => aurora_i18n::tr!("ui-appearance-items-right-forearm"),
        "L Upper Arm" => aurora_i18n::tr!("ui-appearance-items-left-upper-arm"),
        "L Forearm" => aurora_i18n::tr!("ui-appearance-items-left-forearm"),
        "Right Hip" => aurora_i18n::tr!("ui-appearance-items-right-hip"),
        "R Upper Leg" => aurora_i18n::tr!("ui-appearance-items-right-upper-leg"),
        "R Lower Leg" => aurora_i18n::tr!("ui-appearance-items-right-lower-leg"),
        "Left Hip" => aurora_i18n::tr!("ui-appearance-items-left-hip"),
        "L Upper Leg" => aurora_i18n::tr!("ui-appearance-items-left-upper-leg"),
        "L Lower Leg" => aurora_i18n::tr!("ui-appearance-items-left-lower-leg"),
        "Stomach" => aurora_i18n::tr!("ui-appearance-items-stomach"),
        "Left Pec" => aurora_i18n::tr!("ui-appearance-items-left-pec-2"),
        "Right Pec" => aurora_i18n::tr!("ui-appearance-items-right-pec"),
        "Neck" => aurora_i18n::tr!("ui-appearance-items-neck"),
        "Avatar Center" => aurora_i18n::tr!("ui-appearance-items-avatar-center-2"),
        "Left Ring Finger" => aurora_i18n::tr!("ui-appearance-items-left-ring-finger"),
        "Right Ring Finger" => aurora_i18n::tr!("ui-appearance-items-right-ring-finger"),
        "Tail Base" => aurora_i18n::tr!("ui-appearance-items-tail-base"),
        "Tail Tip" => aurora_i18n::tr!("ui-appearance-items-tail-tip"),
        "Left Wing" => aurora_i18n::tr!("ui-appearance-items-left-wing"),
        "Right Wing" => aurora_i18n::tr!("ui-appearance-items-right-wing"),
        "Jaw" => aurora_i18n::tr!("ui-appearance-items-jaw-2"),
        "Alt Left Ear" => aurora_i18n::tr!("ui-appearance-items-alt-left-ear-2"),
        "Alt Right Ear" => aurora_i18n::tr!("ui-appearance-items-alt-right-ear-2"),
        "Alt Left Eye" => aurora_i18n::tr!("ui-appearance-items-left-eye-alt"),
        "Alt Right Eye" => aurora_i18n::tr!("ui-appearance-items-right-eye-alt"),
        "Tongue" => aurora_i18n::tr!("ui-appearance-items-tongue"),
        "Groin" => aurora_i18n::tr!("ui-appearance-items-groin"),
        "Left Hind Foot" => aurora_i18n::tr!("ui-appearance-items-left-hind-foot-2"),
        "Right Hind Foot" => aurora_i18n::tr!("ui-appearance-items-right-hind-foot"),
        "Center 2" => aurora_i18n::tr!("ui-appearance-items-center-2-2"),
        "Top Right" => aurora_i18n::tr!("ui-appearance-items-top-right"),
        "Top" => aurora_i18n::tr!("ui-appearance-items-top"),
        "Top Left" => aurora_i18n::tr!("ui-appearance-items-top-left"),
        "Center" => aurora_i18n::tr!("ui-appearance-items-center-3"),
        "Bottom Left" => aurora_i18n::tr!("ui-appearance-items-bottom-left-2"),
        "Bottom" => aurora_i18n::tr!("ui-appearance-items-bottom-2"),
        "Bottom Right" => aurora_i18n::tr!("ui-appearance-items-bottom-right-2"),
        _ => name,
    }
}

pub(super) fn profile(ctx: &egui::Context, p: &Palette, world: &World, st: &mut AppearanceUi, actions: &mut Vec<Action>) {
    let Some(item) = st.profile_item.and_then(|id| world.inventory.items.get(&id)) else {
        return;
    };
    let mut open = true;
    widgets::Floater::new(
        "appearance_item_profile",
        aurora_i18n::tr!("ui-appearance-items-object-profile"),
        egui::pos2(430.0, 90.0),
        Vec2::new(370.0, 260.0),
    )
    .fixed()
    .show(ctx, p, &mut open, |ui| {
        ui.set_width(370.0);
        ui.add(egui::Label::new(RichText::new(&item.name).size(17.0).strong()).wrap());
        if !item.desc.is_empty() {
            ui.add(egui::Label::new(&item.desc).wrap());
        }
        ui.add_space(8.0);
        // RLVa `@shownames`, as LLSidepanelItemInfo::refreshFromItem
        // (indra/newview/llsidepaneliteminfo.cpp): the owner is hidden unless
        // excepted, the creator only when they also own the item or stand in
        // a region around; a hidden name opens no profile.
        let [owner, creator] = crate::ui::inventory::resident_scopes(item);
        for (label, (id, scope)) in [
            (aurora_i18n::tr!("common-creator"), creator),
            (aurora_i18n::tr!("common-owner"), owner),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                if id.is_nil() {
                    return;
                }
                let name = world
                    .person_name_in(scope, &id)
                    .unwrap_or_else(|| aurora_i18n::tr!("ui-appearance-items-show-profile").into());
                if !world.rlva_shows_name(scope, id) {
                    ui.label(RichText::new(name).color(p.muted));
                } else if ui.link(name).clicked() {
                    // the name is shown here whoever stands around
                    crate::ui::profile::request_open_in(ctx, NameScope::Roster, id);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("ui-appearance-items-next-owner-permissions"));
        });
        ui.label(format!(
            "{} · {} · {}",
            if item.next_owner_mask & 0x8000 != 0 {
                aurora_i18n::tr!("common-copy")
            } else {
                aurora_i18n::tr!("ui-appearance-items-no-copy")
            },
            if item.next_owner_mask & 0x4000 != 0 {
                aurora_i18n::tr!("ui-appearance-items-modify")
            } else {
                aurora_i18n::tr!("ui-appearance-items-no-modify")
            },
            if item.next_owner_mask & 0x2000 != 0 {
                aurora_i18n::tr!("ui-appearance-items-transfer")
            } else {
                aurora_i18n::tr!("ui-appearance-items-no-transfer")
            }
        ));
        ui.add_space(8.0);
        // show_item_original (llinventoryfunctions.cpp) also refuses @showinv here.
        if ui
            .add_enabled_ui(!world.rlva.has("showinv"), |ui| {
                widgets::flat_button(ui, p, aurora_i18n::tr!("ui-appearance-items-show-original"))
            })
            .inner
            .clicked()
        {
            actions.push(Action::ShowOriginal(item.id));
        }
    });
    if !open {
        st.profile_item = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wearable_sort_keeps_system_items_first_and_preserves_layer_order() {
        use aurora_net::outfits::OutfitLink;
        let mut inv = crate::world::inventory::Inventory::default();
        let mut links = Vec::new();
        for (id, asset_type, flags, name, desc) in [
            (1, 6, 0, "AAA attachment", "@0"),
            (2, 5, 14, "AAA inner tattoo", "@1400"),
            (3, 5, 14, "ZZZ outer tattoo", "@1401"),
            (4, 5, 5, "ZZZ pants", "@500"),
            (5, 13, 1, "ZZZ skin", ""),
            (6, 5, 13 | 0x100, "ZZZ alpha", ""),
            (7, 5, 15, "ZZZ physics", "unrelated description"),
            (8, 6, 0, "bbb attachment", ""),
            (9, 13, 3, "AAA eyes", ""),
        ] {
            let id = Uuid::from_u128(id);
            inv.add_items(vec![InvItem {
                id,
                asset_type,
                flags,
                name: name.into(),
                ..Default::default()
            }]);
            links.push(OutfitLink {
                target: id,
                name: name.into(),
                desc: desc.into(),
                folder: false,
                inv_type: 18,
            });
        }
        // An unresolved original and a folder link must never displace known wearables.
        links.push(OutfitLink {
            target: Uuid::from_u128(10),
            name: "AAA missing".into(),
            desc: String::new(),
            folder: false,
            inv_type: 18,
        });
        links.push(OutfitLink {
            target: Uuid::from_u128(11),
            name: "AAA folder".into(),
            desc: String::new(),
            folder: true,
            inv_type: 8,
        });
        // the outer tattoo above the inner one, though "AAA" comes first
        let mut sorted = links.clone();
        sort_links(&inv, &mut sorted);
        assert_eq!(
            sorted.iter().map(|l| l.target.as_u128()).collect::<Vec<_>>(),
            [5, 9, 4, 6, 3, 2, 7, 1, 8, 11, 10]
        );
    }
}
