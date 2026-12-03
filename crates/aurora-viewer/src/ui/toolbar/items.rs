// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerinventory.cpp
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
//! The button stands on its own (human decision, 2026-12-02): its command
//! is `item:<kind>:<the asset's id>`, so it works in every account the bars
//! are shared with, whether that account has the item or not, and whatever
//! became of the item since. The bars' settings are shared by the accounts
//! and exported with an interface, so only an item the agent holds with
//! copy, modify and transfer makes a button: the rule that lets an asset's
//! id be shown (`actions::held` against `actions::FULL`, as
//! `actions::asset_uuid_shown`: LLViewerInventoryItem::getProtectedAssetUUID
//! and getIsFullPerm, indra/newview/llviewerinventory.cpp), asked of the
//! item dragged itself, which is stricter: a restricted copy makes no
//! button even when another item holds the same asset whole. Any other
//! landmark or environment is refused where it is let go, and says why
//! (`Offer::Restricted`).
//!
//! Its name on the bars is its button's (`tooltip`): the item's as it was
//! dropped, until "Edit button…" gives it another, which never renames the
//! item (`item_names` keeps the first: the name an emptied field returns to).

use super::{Drag, ToolbarSettings, ToolbarUi};
use crate::ui::skin::ToolButton;
use crate::world::env_select::SettingsKind;
use crate::world::inventory::Inventory;
use crate::world::inventory::actions::{FULL, held};
use aurora_net::inventory::InvItem;
use egui::Id;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

/// The prefix of an inventory item's button's command.
pub const PREFIX: &str = "item:";

/// The Trash's folder type.
const TRASH: i32 = 14;

/// How far from a button of the bars an item they refuse still says so.
const NEAR: f32 = 10.0;

/// What a click on an item's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A teleport to the landmark, by its asset.
    Landmark(Uuid),
    /// The environment applied to the agent alone, by its asset and what it
    /// sets.
    Environment(Uuid, SettingsKind),
}

impl Kind {
    pub fn asset(self) -> Uuid {
        match self {
            Kind::Landmark(asset) | Kind::Environment(asset, _) => asset,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Kind::Landmark(_) => "landmark",
            Kind::Environment(_, SettingsKind::Sky) => "sky",
            Kind::Environment(_, SettingsKind::Water) => "water",
            Kind::Environment(_, SettingsKind::Day) => "day",
        }
    }
}

pub fn command(kind: Kind) -> String {
    format!("{PREFIX}{}:{}", kind.code(), kind.asset())
}

/// What the button of `command` does, when it is an item's: only the
/// command as `command` writes it, so that one asset has one button.
pub fn target(command: &str) -> Option<Kind> {
    let (code, asset) = command.strip_prefix(PREFIX)?.split_once(':')?;
    let asset = asset.parse::<Uuid>().ok().filter(|asset| !asset.is_nil())?;
    let kind = match code {
        "landmark" => Kind::Landmark(asset),
        "sky" => Kind::Environment(asset, SettingsKind::Sky),
        "water" => Kind::Environment(asset, SettingsKind::Water),
        "day" => Kind::Environment(asset, SettingsKind::Day),
        _ => return None,
    };
    (self::command(kind) == command).then_some(kind)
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

/// What the bars answer an inventory entry dragged to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// The button it makes there, with the inventory's icon of its type and
    /// the item's name.
    Button(ToolButton),
    /// A landmark or an environment whose asset the agent does not hold
    /// with copy, modify and transfer: no button, its id is not the bars'
    /// to keep.
    Restricted,
}

/// What the inventory entry `id` is to the bars: its original's answer when
/// it is a link. None for a folder, a kind that has no button, or an item
/// of the Trash: the bars leave those to whatever else takes them.
pub fn offer(inv: &Inventory, id: Uuid) -> Option<Offer> {
    let original = crate::world::inventory::actions::original(inv, id)?;
    let it = inv.items.get(&original)?;
    if inv.in_folder_type(original, TRASH) {
        return None;
    }
    let kind = kind(it)?;
    // the item dragged itself, read now: an exact answer at no cost, where
    // the inventory's set of free assets is a scan kept for a moment
    if held(inv, it) & FULL != FULL {
        return Some(Offer::Restricted);
    }
    Some(Offer::Button(ToolButton {
        command: command(kind),
        icon: crate::ui::inventory::item_icon(it.asset_type, it.inv_type, it.flags).into(),
        tooltip: it.name.clone(),
    }))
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
/// placed keeps its item's name (the one it was dropped with), and one gone
/// from every bar and block leaves nothing behind, its shortcut and its
/// look included: it is in no catalogue to come back from. A button whose
/// command names no asset (a file written by hand) is no button, and goes.
pub(super) fn reconcile(settings: &mut ToolbarSettings) {
    let stray = |button: &ToolButton| is_item(&button.command) && target(&button.command).is_none();
    let strays = buttons(settings).any(stray);
    if strays {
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
    if placed.is_empty() && settings.item_names.is_empty() && !strays {
        return;
    }
    let commands: HashSet<&str> = placed.iter().map(|(command, _)| command.as_str()).collect();
    let gone = |key: &String| is_item(key) && !commands.contains(key.as_str());
    settings.item_names.retain(|command, _| commands.contains(command.as_str()));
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
    match target(command) {
        Some(Kind::Landmark(_)) => locks.landmarks,
        Some(Kind::Environment(..)) => locks.environments,
        None => false,
    }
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

    /// The single inventory entry `dragged` is one the bars refuse
    /// (`Offer::Restricted`): held over their buttons, out of the window it
    /// came from, the cursor says it will not land, and the world leaves it
    /// too (`claims`). Let go there, the app says why
    /// (`take_item_refused`). Locked bars say nothing: they take no button
    /// at all.
    pub fn refuse_item(&mut self, ctx: &egui::Context, dragged: Uuid, settings: &ToolbarSettings) {
        if settings.locked || !self.out_of_source(ctx, dragged) || !over_buttons(ctx, settings) {
            return;
        }
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        ctx.data_mut(|data| data.insert_temp(claim_id(), frame));
        crate::ui::inventory::drag::feedback(ctx, egui::CursorIcon::NotAllowed);
        self.item_refused |= ctx.input(|input| input.pointer.button_released(egui::PointerButton::Primary));
    }

    /// Whether an item the bars refuse was let go on them since the last
    /// call.
    pub fn take_item_refused(&mut self) -> bool {
        std::mem::take(&mut self.item_refused)
    }
}

/// Whether the pointer is on a button of the bars, their drawers or their
/// floating blocks, or right beside one: where an item of the inventory
/// would make a button.
fn over_buttons(ctx: &egui::Context, settings: &ToolbarSettings) -> bool {
    let Some(pos) = ctx.pointer_interact_pos() else {
        return false;
    };
    buttons(settings)
        .filter_map(|button| ctx.read_response(crate::ui::bars::tool_button_id(&button.command)))
        // (a button of the bars at their own scale, on the screen)
        .map(|response| crate::ui::bar_scale::layer_rect_on_screen(ctx, response.layer_id, response.rect))
        .any(|rect| rect.is_positive() && rect.expand(NEAR).contains(pos))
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
