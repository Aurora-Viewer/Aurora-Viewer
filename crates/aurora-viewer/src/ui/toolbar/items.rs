// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerinventory.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory items standing on the bars as buttons (Aurora's own, human
//! request, 2026-12-02): a landmark or an environment dragged from the
//! inventory onto a bar, a block, a drawer or another button's face becomes
//! a button there, through the drop path of every toolbar button. A click
//! does what the item does: a landmark teleports there as a favourite does,
//! an environment becomes the agent's own (the app's
//! `toolbar_item_clicked`). Only these two kinds for now.
//!
//! A button names what it acts on in one of two ways. An item the agent
//! holds with copy, modify and transfer stands on its own (human decision,
//! 2026-12-02): its command is `item:<kind>:<the asset's id>`, so it works
//! in every account, whether that account has the item or not, and whatever
//! became of the item since. The rule is the one that lets an asset's id be
//! shown (`actions::held` against `actions::FULL`, as
//! `actions::asset_uuid_shown`: LLViewerInventoryItem::getProtectedAssetUUID
//! and getIsFullPerm, indra/newview/llviewerinventory.cpp), asked of the
//! item dragged itself, which is stricter: a restricted copy keeps no id
//! even when another item holds the same asset whole.
//!
//! Any other landmark or environment makes a button too (human request,
//! 2026-12-03), which names no asset: the saved interfaces are shared by
//! the accounts of the PC and exported to notecards, so its id is not the
//! bars' to keep. Its command is `item:<kind>:at-<tag>` and the bars keep
//! where the entry dragged is, its folders and its name (`place`,
//! `ToolbarSettings::item_places`). Each account finds an entry of that
//! name at that place in its own inventory when the button is used, and
//! does with it what the inventory lets it do whatever its permissions: a
//! teleport to a landmark (LLLandmarkBridge::performAction "teleport",
//! indra/newview/llinventorybridge.cpp) and "Apply only to myself"
//! (`actions::environment_applies_locally`). An account without such an
//! entry has the button dimmed, and told why (`unavailable`).
//!
//! Its name on the bars is its button's (`tooltip`): the item's as it was
//! dropped, until "Edit button…" gives it another, which never renames the
//! item (`item_names` keeps the first: the name an emptied field returns to).

pub mod place;

use super::{Drag, ToolbarSettings, ToolbarUi, structure};
use crate::ui::skin::ToolButton;
use crate::world::env_select::SettingsKind;
use crate::world::inventory::Inventory;
use crate::world::inventory::actions::{FULL, held};
use aurora_net::inventory::InvItem;
use egui::Id;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

/// The prefix of an inventory item's button's command.
pub const PREFIX: &str = "item:";

/// The Trash's folder type.
const TRASH: i32 = 14;

/// What a click on an item's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A teleport to the landmark, by its asset.
    Landmark(Uuid),
    /// The environment applied to the agent alone, by its asset and what it
    /// sets.
    Environment(Uuid, SettingsKind),
}

/// What an item's button does, whatever names its item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Landmark,
    Environment(SettingsKind),
}

impl What {
    fn code(self) -> &'static str {
        match self {
            What::Landmark => "landmark",
            What::Environment(SettingsKind::Sky) => "sky",
            What::Environment(SettingsKind::Water) => "water",
            What::Environment(SettingsKind::Day) => "day",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "landmark" => What::Landmark,
            "sky" => What::Environment(SettingsKind::Sky),
            "water" => What::Environment(SettingsKind::Water),
            "day" => What::Environment(SettingsKind::Day),
            _ => return None,
        })
    }
}

impl Kind {
    pub fn asset(self) -> Uuid {
        match self {
            Kind::Landmark(asset) | Kind::Environment(asset, _) => asset,
        }
    }

    pub fn what(self) -> What {
        match self {
            Kind::Landmark(_) => What::Landmark,
            Kind::Environment(_, kind) => What::Environment(kind),
        }
    }
}

pub fn command(kind: Kind) -> String {
    format!("{PREFIX}{}:{}", kind.what().code(), kind.asset())
}

/// What the button of `command` does, when it names an asset: only the
/// command as `command` writes it, so that one asset has one button.
pub fn target(command: &str) -> Option<Kind> {
    let (code, asset) = command.strip_prefix(PREFIX)?.split_once(':')?;
    let asset = asset.parse::<Uuid>().ok().filter(|asset| !asset.is_nil())?;
    let kind = match What::from_code(code)? {
        What::Landmark => Kind::Landmark(asset),
        What::Environment(kind) => Kind::Environment(asset, kind),
    };
    (self::command(kind) == command).then_some(kind)
}

/// What the button of `command` does, an asset's or a place's.
pub fn what(command: &str) -> Option<What> {
    target(command).map(Kind::what).or_else(|| place::what(command))
}

pub fn is_item(command: &str) -> bool {
    command.starts_with(PREFIX)
}

/// What the button of `item` would do, when it is of a kind that has a
/// button: a landmark or an environment, with an asset.
pub fn kind(item: &InvItem) -> Option<Kind> {
    if item.asset_type == 3 && !item.asset_id.is_nil() {
        return Some(Kind::Landmark(item.asset_id));
    }
    if crate::world::inventory::actions::environment_applies_locally(item) {
        return SettingsKind::from_flags(item.flags).map(|kind| Kind::Environment(item.asset_id, kind));
    }
    None
}

/// What the bars answer an inventory entry dragged to them: the button it
/// makes there, with the inventory's icon of its type and the item's name,
/// and where its item is when the button names no asset (`place`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub button: ToolButton,
    pub place: Option<place::Place>,
}

/// What the inventory entry `id` is to the bars: its original's button when
/// it is a link, at the link's own place. None for a folder, a kind that
/// has no button, or an item of the Trash: the bars leave those to whatever
/// else takes them.
pub fn offer(inv: &Inventory, id: Uuid) -> Option<Offer> {
    let original = crate::world::inventory::actions::original(inv, id)?;
    let it = inv.items.get(&original)?;
    if inv.in_folder_type(original, TRASH) {
        return None;
    }
    let kind = kind(it)?;
    // the item dragged itself, read now: an exact answer at no cost, where
    // the inventory's set of free assets is a scan kept for a moment
    let (command, place) = if held(inv, it) & FULL == FULL {
        (command(kind), None)
    } else {
        // its asset's id is not the bars' to keep: the entry's place is,
        // unless it is in the Trash, where nothing is looked for
        let place = place::of(inv, id).filter(|_| !inv.in_folder_type(id, TRASH))?;
        (place::command(kind.what(), &place), Some(place))
    };
    Some(Offer {
        button: ToolButton {
            command,
            icon: crate::ui::inventory::item_icon(it.asset_type, it.inv_type, it.flags).into(),
            // (a link's own name when the button looks for the link)
            tooltip: place.as_ref().map_or_else(|| it.name.clone(), |place| place.name.clone()),
        },
        place,
    })
}

fn buttons(settings: &ToolbarSettings) -> impl Iterator<Item = &ToolButton> {
    settings
        .buttons
        .iter()
        .flatten()
        .chain(&settings.top)
        .chain(&settings.left)
        .chain(&settings.right)
        .chain(settings.drawers.values().flat_map(|drawer| &drawer.buttons))
}

/// After an edit, and when the settings are read: an item's button just
/// placed keeps its item's name (the one it was dropped with) and, when it
/// names no asset, the place its drag offered; one gone from every bar and
/// block leaves nothing behind, its shortcut, its look and its place
/// included: it is in no catalogue to come back from. A button whose
/// command names neither an asset nor a place the bars know (a file
/// written by hand) is no button, and goes.
pub(super) fn reconcile(settings: &mut ToolbarSettings) {
    // one Window tray placement item, on a bar only; a later copy or one
    // dropped into a drawer or floating block is dropped (the dock's
    // above-dock fallback stands when it is nowhere)
    let mut tray_seen = false;
    let mut keep_tray = |button: &mut ToolButton| {
        if structure::is_tray(&button.command) {
            if tray_seen {
                return false;
            }
            tray_seen = true;
        }
        true
    };
    if let Some(buttons) = settings.buttons.as_mut() {
        buttons.retain_mut(&mut keep_tray);
    }
    for buttons in [&mut settings.top, &mut settings.left, &mut settings.right] {
        buttons.retain_mut(&mut keep_tray);
    }
    for drawer in settings.drawers.values_mut() {
        drawer.buttons.retain(|button| !structure::is_tray(&button.command));
    }
    if !buttons(settings).any(|button| is_item(&button.command)) && settings.item_names.is_empty() && settings.item_places.is_empty() {
        return;
    }
    settings.item_places.retain(|command, place| place::valid(command, place));
    let dropped: Vec<String> = buttons(settings)
        .map(|button| &button.command)
        .filter(|command| place::what(command).is_some() && !settings.item_places.contains_key(*command))
        .cloned()
        .collect();
    for command in dropped {
        if let Some(place) = place::offered(&command).filter(|place| place::valid(&command, place)) {
            settings.item_places.insert(command, place);
        }
    }
    let places: HashSet<String> = settings.item_places.keys().cloned().collect();
    let stray = |button: &ToolButton| is_item(&button.command) && target(&button.command).is_none() && !places.contains(&button.command);
    if buttons(settings).any(stray) {
        if let Some(buttons) = settings.buttons.as_mut() {
            buttons.retain(|button| !stray(button));
        }
        for bar in [&mut settings.top, &mut settings.left, &mut settings.right] {
            bar.retain(|button| !stray(button));
        }
        for drawer in settings.drawers.values_mut() {
            drawer.buttons.retain(|button| !stray(button));
        }
    }
    let placed: Vec<(String, String)> = buttons(settings)
        .filter(|button| is_item(&button.command))
        .map(|button| (button.command.clone(), button.tooltip.clone()))
        .collect();
    let commands: HashSet<&str> = placed.iter().map(|(command, _)| command.as_str()).collect();
    let gone = |key: &String| is_item(key) && !commands.contains(key.as_str());
    settings.item_names.retain(|command, _| commands.contains(command.as_str()));
    settings.item_places.retain(|command, _| commands.contains(command.as_str()));
    settings.appearance.retain(|key, _| !gone(key));
    settings.shortcuts.retain(|key, _| !gone(key));
    for (command, name) in placed {
        settings.item_names.entry(command).or_insert(name);
    }
}

/// What RLVa refuses of the items' buttons this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Locks {
    /// The teleports to a landmark.
    pub landmarks: bool,
    /// A change of the agent's environment (`@setenv`). The button is the
    /// viewer's own control, as the environment windows' picks, not the
    /// inventory entry that RLVa lets through.
    pub environments: bool,
}

fn locks_id() -> Id {
    Id::unique("toolbar_item_locks")
}

fn cargo_id() -> Id {
    Id::unique("toolbar_item_cargo")
}

fn claim_id() -> Id {
    Id::unique("toolbar_item_claim")
}

fn sought_id() -> Id {
    Id::unique("toolbar_item_sought")
}

/// Given by the app before the bars are drawn.
pub fn publish(ctx: &egui::Context, locks: Locks) {
    ctx.data_mut(|data| data.insert_temp(locks_id(), locks));
}

/// Whether RLVa locks the button of `command`, an item's.
pub fn locked(ctx: &egui::Context, command: &str) -> bool {
    if !is_item(command) {
        return false;
    }
    let locks = ctx.data(|data| data.get_temp::<Locks>(locks_id())).unwrap_or_default();
    match what(command) {
        Some(What::Landmark) => locks.landmarks,
        Some(What::Environment(_)) => locks.environments,
        None => false,
    }
}

/// What the account's inventory answered the places of the bars' buttons,
/// kept until the inventory or the places change (`ToolbarUi::seek_items`).
#[derive(Default)]
pub(super) struct Sought {
    inventory: Option<(Uuid, u64, usize)>,
    commands: Vec<String>,
    found: Arc<HashMap<String, place::Found>>,
}

/// Why the button of `command` has nothing to do in this account now: its
/// item is not at its place, or that place is not read yet. None for a
/// button that names an asset, and for one whose item is there.
pub fn unavailable(ctx: &egui::Context, command: &str) -> Option<place::Found> {
    if !is_item(command) {
        return None;
    }
    ctx.data(|data| data.get_temp::<Arc<HashMap<String, place::Found>>>(sought_id()))?
        .get(command)
        .copied()
        .filter(|found| !matches!(found, place::Found::Item(_)))
}

/// What a button's tip and a notice say of an item that is not there
/// (`unavailable`), by the place the bars keep for `command`.
pub fn reason(settings: &ToolbarSettings, command: &str, found: place::Found) -> String {
    let Some(place) = settings.item_places.get(command) else {
        return String::new();
    };
    match found {
        place::Found::Item(_) => String::new(),
        place::Found::Loading => aurora_i18n::tr!("toolbar-item-loading").into(),
        place::Found::Missing => aurora_i18n::tr!("toolbar-item-missing", name = place.name.clone(), folder = place::folder(place)),
    }
}

/// What the button of `command` acts on in `inv` now: its asset, or the
/// item this account has at its place.
pub fn resolve(settings: &ToolbarSettings, inv: &Inventory, command: &str) -> Option<place::Found> {
    if let Some(kind) = target(command) {
        return Some(place::Found::Item(kind));
    }
    Some(place::find(inv, place::what(command)?, settings.item_places.get(command)?))
}

/// The inventory drag the bars follow: the entry dragged, and the window it
/// was taken from.
#[derive(Default)]
pub(super) struct Carry {
    dragged: Option<Uuid>,
    source: Option<egui::LayerId>,
}

/// The button an inventory drag carries, as the bars' own drag of a button
/// from the catalogue.
#[derive(Clone)]
struct Cargo {
    dragged: Uuid,
    drag: Arc<Drag>,
}

impl ToolbarUi {
    /// Whether the pointer has left the window the inventory entry
    /// `dragged` was taken from: a drag inside the inventory is none of the
    /// bars' business.
    fn out_of_source(&mut self, ctx: &egui::Context, dragged: Uuid) -> bool {
        let over = ctx.pointer_interact_pos().and_then(|pos| ctx.layer_id_at(pos));
        if self.item_carry.dragged != Some(dragged) {
            self.item_carry = Carry {
                dragged: Some(dragged),
                source: over,
            };
        }
        over != self.item_carry.source
    }

    /// Given by the app before the bars are drawn: the single inventory
    /// entry a left-button drag carries, and the button it would make
    /// (`Offer::Button`), if any. The bars take it as a button dragged from
    /// their catalogue once the pointer has left the window it came from: a
    /// drag inside the inventory leaves them as they are. Locked bars take
    /// none.
    pub fn carry_item(&mut self, ctx: &egui::Context, cargo: Option<(Uuid, ToolButton)>, locked: bool) {
        let cargo = cargo.filter(|_| !locked).and_then(|(dragged, button)| {
            self.out_of_source(ctx, dragged).then(|| Cargo {
                dragged,
                drag: Arc::new(Drag {
                    button,
                    from: None,
                    members: Vec::new(),
                }),
            })
        });
        if cargo.is_none() && self.item_carry.dragged.is_some() && crate::ui::inventory::drag::carried_ids(ctx).is_none() {
            self.item_carry = Carry::default();
        }
        ctx.data_mut(|data| data.insert_temp(cargo_id(), cargo));
    }

    /// Given by the app before the bars are drawn: the account's inventory
    /// is asked for the items of the buttons that name a place, once per
    /// change of the inventory or of those places, and the bars dim the
    /// buttons whose item is not there (`unavailable`).
    pub fn seek_items(&mut self, ctx: &egui::Context, settings: &ToolbarSettings, inv: &Inventory) {
        let sought = &mut self.item_sought;
        if settings.item_places.is_empty() {
            if !sought.commands.is_empty() {
                *sought = Sought::default();
                ctx.data_mut(|data| data.remove_temp::<Arc<HashMap<String, place::Found>>>(sought_id()));
            }
            return;
        }
        let inventory = Some((inv.root, inv.generation, inv.folders.len()));
        if sought.inventory != inventory || !sought.commands.iter().eq(settings.item_places.keys()) {
            sought.inventory = inventory;
            sought.commands = settings.item_places.keys().cloned().collect();
            sought.found = Arc::new(
                settings
                    .item_places
                    .iter()
                    .filter_map(|(command, place)| Some((command.clone(), place::find(inv, place::what(command)?, place))))
                    .collect(),
            );
        }
        ctx.data_mut(|data| data.insert_temp(sought_id(), sought.found.clone()));
    }
}

/// The inventory item the bars would take now, as a button's drag: none
/// once the drag ended, or another place took it earlier in the frame.
pub(super) fn cargo(ctx: &egui::Context) -> Option<Arc<Drag>> {
    let cargo = ctx.data(|data| data.get_temp::<Option<Cargo>>(cargo_id())).flatten()?;
    (crate::ui::inventory::drag::carried_ids(ctx)? == [cargo.dragged]).then_some(cargo.drag)
}

/// A place of the bars takes the inventory item held over it, or just took
/// it: the world leaves the drop to them (`claims`), and the cursor says it
/// lands.
pub(super) fn claim(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| data.insert_temp(claim_id(), frame));
    crate::ui::inventory::drag::feedback(ctx, egui::CursorIcon::Copy);
}

/// Whether the bars answer for the inventory item dragged, to take it or to
/// refuse it: nothing of the world takes it there (a landmark's portal, an
/// avatar, an object's contents). The space around a bar is the world's to
/// egui, and the bars' to a button dropped. The claim of the frame before
/// holds too, for what reads the drag before the bars are drawn.
pub fn claims(ctx: &egui::Context) -> bool {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|data| data.get_temp::<u64>(claim_id()))
        .is_some_and(|claimed| claimed + 1 >= frame)
}

/// The button of `command` as the bars have it, its name and its look as
/// "Edit button…" left them: an item dropped again moves its button.
pub fn placed<'a>(settings: &'a ToolbarSettings, command: &str) -> Option<&'a ToolButton> {
    buttons(settings).find(|button| button.command == command)
}

#[cfg(test)]
mod tests;
