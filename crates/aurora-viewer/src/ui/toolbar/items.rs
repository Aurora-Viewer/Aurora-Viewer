//! Inventory items standing on the bars as buttons (Aurora's own, human
//! request, 2026-12-02): an item dragged from the inventory onto a bar, a
//! block, a drawer or another button's face becomes a button there, through
//! the drop path of every toolbar button. A click does what the item does:
//! a landmark teleports there as a favourite does, an environment becomes
//! the agent's own as the inventory's "Apply only to myself" (the app's
//! `toolbar_item_clicked`). Only these two kinds for now.
//!
//! Its command is `item:<the item's id>`, an inventory link dropped standing
//! for its original. Its name on the bars is its button's (`tooltip`): the
//! item's own while "Edit button…" gave it none, followed when the item is
//! renamed (`item_names` keeps the item's name as last seen, to tell the two
//! apart); a name given there never renames the item. The bars being shared
//! by every account, a button whose item is not in the inventory logged in,
//! or went to the Trash, is dimmed and does nothing.

use super::{Drag, ToolbarSettings, ToolbarUi};
use crate::ui::skin::ToolButton;
use crate::world::env_select::SettingsKind;
use crate::world::inventory::Inventory;
use aurora_net::inventory::InvItem;
use egui::Id;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

/// The prefix of an inventory item's button's command.
pub const PREFIX: &str = "item:";

/// The Trash's folder type.
const TRASH: i32 = 14;

pub fn command(item: Uuid) -> String {
    format!("{PREFIX}{item}")
}

/// The inventory item of a button's command, when it is one's.
pub fn item(command: &str) -> Option<Uuid> {
    command.strip_prefix(PREFIX)?.parse().ok()
}

pub fn is_item(command: &str) -> bool {
    command.starts_with(PREFIX)
}

/// What a click on an item's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A teleport to the landmark, by its asset.
    Landmark(Uuid),
    /// The environment applied to the agent alone, by its asset and what it
    /// sets (`actions::environment_applies_locally`: whatever its
    /// permissions, as the inventory's entry).
    Environment(Uuid, SettingsKind),
}

/// What the button of `item` does, when it is of a kind that has a button:
/// a landmark or an environment, with an asset.
pub fn kind(item: &InvItem) -> Option<Kind> {
    if item.asset_type == 3 && !item.asset_id.is_nil() {
        return Some(Kind::Landmark(item.asset_id));
    }
    if crate::world::inventory::actions::environment_applies_locally(item) {
        return SettingsKind::from_flags(item.flags).map(|kind| Kind::Environment(item.asset_id, kind));
    }
    None
}

/// What the button of the item `id` does now: nothing while the item is not
/// in the inventory, or is in the Trash.
pub fn action(inv: &Inventory, id: Uuid) -> Option<Kind> {
    inv.items.get(&id).filter(|_| !inv.in_folder_type(id, TRASH)).and_then(kind)
}

/// The button the inventory entry `id` makes when dropped on a bar: its
/// original's when it is a link, with the inventory's icon of its type and
/// the item's name. None for a folder, a kind that has no button, or an
/// item of the Trash.
pub fn button(inv: &Inventory, id: Uuid) -> Option<ToolButton> {
    let original = crate::world::inventory::actions::original(inv, id)?;
    let it = inv.items.get(&original)?;
    action(inv, original)?;
    Some(ToolButton {
        command: command(original),
        icon: crate::ui::inventory::item_icon(it.asset_type, it.inv_type, it.flags).into(),
        tooltip: it.name.clone(),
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

fn buttons_mut(settings: &mut ToolbarSettings) -> impl Iterator<Item = &mut ToolButton> {
    settings
        .buttons
        .iter_mut()
        .flatten()
        .chain(&mut settings.top)
        .chain(&mut settings.left)
        .chain(&mut settings.right)
        .chain(settings.drawers.values_mut().flat_map(|drawer| &mut drawer.buttons))
}

/// After an edit: an item's button just placed keeps its item's name (the
/// one it was dropped with), and one gone from every bar and block leaves
/// nothing behind, its shortcut and its look included: it is in no
/// catalogue to come back from.
pub(super) fn reconcile(settings: &mut ToolbarSettings) {
    let placed: Vec<(String, String)> = buttons(settings)
        .filter(|button| is_item(&button.command))
        .map(|button| (button.command.clone(), button.tooltip.clone()))
        .collect();
    if placed.is_empty() && settings.item_names.is_empty() {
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

/// The buttons that show their item's name follow it when the item is
/// renamed in the inventory; one "Edit button…" named keeps its name.
/// Whether a name changed.
pub fn sync_names(settings: &mut ToolbarSettings, inv: &Inventory) -> bool {
    let renamed: Vec<(String, String, String)> = settings
        .item_names
        .iter()
        .filter_map(|(command, known)| {
            let name = &inv.items.get(&item(command)?)?.name;
            (name != known).then(|| (command.clone(), known.clone(), name.clone()))
        })
        .collect();
    for (command, known, name) in &renamed {
        for button in buttons_mut(settings).filter(|button| &button.command == command && &button.tooltip == known) {
            button.tooltip = name.clone();
        }
        settings.item_names.insert(command.clone(), name.clone());
    }
    !renamed.is_empty()
}

/// An item's button as the bars draw it this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Live {
    /// Its item is in the inventory, out of the Trash, and of a kind that
    /// has a button.
    pub usable: bool,
    /// RLVa refuses what it does (a landmark's teleport).
    pub locked: bool,
    /// Its item is not known yet, the inventory still being read after the
    /// login: the button waits for it, and says so.
    pub loading: bool,
}

/// What each item's button placed is this frame; `teleports` is whether
/// RLVa lets the agent teleport to a landmark.
pub fn live(settings: &ToolbarSettings, inv: &Inventory, teleports: bool) -> BTreeMap<String, Live> {
    settings
        .item_names
        .keys()
        .filter_map(|command| {
            let id = item(command)?;
            let action = action(inv, id);
            Some((
                command.clone(),
                Live {
                    usable: action.is_some(),
                    locked: matches!(action, Some(Kind::Landmark(_))) && !teleports,
                    loading: !inv.background_idle && !inv.items.contains_key(&id),
                },
            ))
        })
        .collect()
}

fn live_id() -> Id {
    Id::unique("toolbar_item_buttons")
}

fn cargo_id() -> Id {
    Id::unique("toolbar_item_cargo")
}

fn claim_id() -> Id {
    Id::unique("toolbar_item_claim")
}

/// Given by the app before the bars are drawn (`live`).
pub fn publish(ctx: &egui::Context, live: BTreeMap<String, Live>) {
    ctx.data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<Arc<BTreeMap<String, Live>>>(live_id());
        if **shown != live {
            *shown = Arc::new(live);
        }
    });
}

fn state(ctx: &egui::Context, command: &str) -> Option<Live> {
    if !is_item(command) {
        return None;
    }
    Some(
        ctx.data(|data| data.get_temp::<Arc<BTreeMap<String, Live>>>(live_id()))
            .and_then(|live| live.get(command).copied())
            .unwrap_or_default(),
    )
}

/// Whether the button of `command` runs: any button but an item's whose
/// item is not there.
pub fn usable(ctx: &egui::Context, command: &str) -> bool {
    state(ctx, command).is_none_or(|live| live.usable)
}

/// Whether RLVa locks the button of `command`, an item's.
pub fn locked(ctx: &egui::Context, command: &str) -> bool {
    state(ctx, command).is_some_and(|live| live.locked)
}

/// Why the button of `command`, an item's, does nothing now.
pub fn unusable_tip(ctx: &egui::Context, command: &str) -> &'static str {
    if state(ctx, command).is_some_and(|live| live.loading) {
        aurora_i18n::tr!("toolbar-item-loading")
    } else {
        aurora_i18n::tr!("toolbar-item-unavailable")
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
    /// Given by the app before the bars are drawn: the single inventory
    /// entry a left-button drag carries, and the button it would make
    /// (`button`), if any. The bars take it as a button dragged from their
    /// catalogue once the pointer has left the window it came from: a drag
    /// inside the inventory leaves them as they are. Locked bars take none.
    pub fn carry_item(&mut self, ctx: &egui::Context, cargo: Option<(Uuid, ToolButton)>, locked: bool) {
        let cargo = cargo.filter(|_| !locked).and_then(|(dragged, button)| {
            let over = ctx.pointer_interact_pos().and_then(|pos| ctx.layer_id_at(pos));
            if self.item_carry.dragged != Some(dragged) {
                self.item_carry = Carry {
                    dragged: Some(dragged),
                    source: over,
                };
            }
            (over != self.item_carry.source).then(|| Cargo {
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

/// Whether a place of the bars takes the inventory item dragged: nothing of
/// the world takes it there (a landmark's portal, an avatar, an object's
/// contents). The space around a bar is the world's to egui, and the bars'
/// to a button dropped. The claim of the frame before holds too, for what
/// reads the drag before the bars are drawn.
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
