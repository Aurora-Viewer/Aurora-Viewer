// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/rlvlocks.h
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What may be done with what the command palette found: Enter, Enter with
//! Ctrl ("where it is") and the small menu of a row. What is worn is only
//! ever added to: replacing it is in the menu, or asks for Enter twice where
//! nothing else is possible (body parts).

use super::entries::{Entry, Run};
use super::{Action, ItemDo};
use crate::ui::environment::EnvAction;
use crate::world::World;
use crate::world::appearance::{self, MAX_CLOTHING_LAYERS};
use crate::world::inventory::Inventory;
use crate::world::inventory::actions as rules;
use crate::world::rlva::WearLocks;
use aurora_i18n::tr;
use aurora_net::inventory::InvItem;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

/// Clothing, body parts and objects by their asset type.
const CLOTHING: i32 = 5;
const OBJECT: i32 = 6;
const BODY_PART: i32 = 13;
/// The clothing worn one at a time, as body parts are.
const PHYSICS: u32 = 15;

/// What Enter does on a row, or an entry of its small menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Deed {
    pub icon: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub action: Action,
}

impl Deed {
    fn new(icon: &'static str, label: &'static str, enabled: bool, action: Action) -> Self {
        Self {
            icon,
            label,
            enabled,
            action,
        }
    }
}

/// How a row acts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Acts {
    pub enter: Deed,
    /// Asked before Enter does it: a second Enter answers.
    pub again: Option<String>,
    /// What Enter takes off for it, as `again` names it.
    pub goes: Option<Uuid>,
    pub more: Vec<Deed>,
    /// Where it is (Ctrl+Enter).
    pub place: Option<Action>,
    /// A lock keeps it on, or off.
    pub locked: bool,
    pub worn: bool,
}

/// What is worn and what is locked, as of this frame.
pub(super) struct Wardrobe<'a> {
    world: &'a World,
    worn: HashSet<Uuid>,
    locks: Arc<WearLocks>,
    /// No layer of clothing can be added to what is worn.
    full: bool,
}

fn one_at_a_time(item: &InvItem) -> bool {
    item.asset_type == BODY_PART || item.asset_type == CLOTHING && item.flags & 0xff == PHYSICS
}

impl<'a> Wardrobe<'a> {
    pub(super) fn new(world: &'a World) -> Self {
        Self::wearing(world, crate::ui::appearance::items::worn_items(world))
    }

    fn wearing(world: &'a World, worn: HashSet<Uuid>) -> Self {
        let items = worn.iter().filter_map(|id| world.inventory.items.get(id));
        let layers = items.filter(|it| it.asset_type == CLOTHING).count();
        Self {
            world,
            full: layers >= MAX_CLOTHING_LAYERS,
            locks: world.rlva_wear_locks(),
            worn,
        }
    }

    /// What is worn where `item` would go: of clothing, the layer that goes.
    fn in_its_place(&self, item: &InvItem) -> Option<&InvItem> {
        let inv = &self.world.inventory;
        if item.asset_type == CLOTHING
            && let Some(top) = appearance::top_layer(inv, item.flags & 0xff).filter(|top| self.worn.contains(&top.id))
        {
            return Some(top);
        }
        let worn = self.worn.iter().filter_map(|id| inv.items.get(id));
        let mut same = worn.filter(|it| it.asset_type == item.asset_type && it.flags & 0xff == item.flags & 0xff);
        same.next()
    }

    pub(super) fn item(&self, item: &InvItem) -> Acts {
        let inv = &self.world.inventory;
        let id = item.id;
        let act = |what| Action::Item(id, what);
        let show = Deed::new("briefcase-filled", tr!("ui-context-show-in-inventory"), true, act(ItemDo::Show));
        let mut acts = Acts {
            enter: show.clone(),
            again: None,
            goes: None,
            more: vec![show],
            place: Some(act(ItemDo::Show)),
            locked: false,
            worn: self.worn.contains(&id),
        };
        match item.asset_type {
            CLOTHING | OBJECT | BODY_PART if crate::ui::inventory::listed_for_sale(inv, id) => {}
            BODY_PART if acts.worn => {}
            CLOTHING | OBJECT | BODY_PART if acts.worn => {
                let free = self.locks.can_remove(id);
                acts.locked = !free;
                acts.enter = Deed::new("minus", tr!("ui-appearance-gallery-take-off"), free, act(ItemDo::TakeOff));
                acts.more.insert(0, acts.enter.clone());
            }
            CLOTHING | OBJECT | BODY_PART => {
                let wear = self.locks.wear(inv, id, 0);
                // (one more layer than can be worn takes the place of the top
                // one of its type, or is refused where there is none)
                let single = one_at_a_time(item);
                let full = self.full && item.asset_type == CLOTHING && !single;
                let replaces = full || single;
                let goes = self.in_its_place(item).filter(|_| replaces);
                // (without room a lock on any layer of its type keeps it off,
                // though only the top one would go, as in Firestorm:
                // RlvWearableLocks::canWear, newview/rlvlocks.h, LGPL 2.1)
                let free = if replaces { wear.replace } else { wear.add };
                let free = free && (!full || goes.is_some());
                acts.locked = !free;
                let label = if replaces { tr!("common-wear") } else { tr!("common-add") };
                acts.enter = Deed::new("plus", label, free, act(ItemDo::Add));
                acts.more.insert(0, acts.enter.clone());
                if replaces {
                    acts.again = goes.map(|it| tr!("command-search-again-item", name = it.name.clone()));
                    acts.goes = goes.map(|it| it.id);
                } else {
                    let label = tr!("command-search-wear-replaces");
                    acts.more
                        .insert(1, Deed::new("shirt-filled", label, wear.replace, act(ItemDo::Wear)));
                }
            }
            _ => {
                acts.enter = Deed::new("external-link", tr!("common-open"), true, act(ItemDo::Open));
                acts.more.insert(0, acts.enter.clone());
            }
        }
        acts
    }
}

/// What may be done with `entry` besides running it; `None` for a command.
pub(super) fn entry(world: &World, entry: &Entry) -> Option<Acts> {
    let Run::Act(action) = &entry.run else { return None };
    let map = |action| {
        let free = crate::ui::context::can_show_on_map(world) && !world.rlva.has("showloc");
        Deed::new("map", tr!("common-show-on-map"), free, action)
    };
    let (icon, label, more) = match action {
        Action::Teleport { asset, .. } => ("location-filled", tr!("common-teleport"), vec![map(Action::ShowOnMap(*asset))]),
        Action::Environment(EnvAction::Pick(..)) => {
            let free = !world.rlva.has("showinv");
            let show = |item| {
                let label = tr!("ui-context-show-in-inventory");
                Deed::new("briefcase-filled", label, free, Action::ShowEnvironment(item))
            };
            let more = entry.item.map(show).into_iter().collect();
            ("sun-filled", tr!("command-search-use-environment"), more)
        }
        _ => return None,
    };
    let enter = Deed::new(icon, label, entry.enabled, action.clone());
    let place = more.last().filter(|deed| deed.enabled).map(|deed| deed.action.clone());
    Some(Acts {
        again: None,
        goes: None,
        place,
        more: std::iter::once(enter.clone()).chain(more).collect(),
        locked: !entry.enabled,
        worn: false,
        enter,
    })
}

/// The folders an item is in, from the top.
pub(super) fn path(inv: &Inventory, item: &InvItem) -> String {
    let above = rules::ancestors(inv, item.parent).filter(|id| *id != inv.root);
    let mut names: Vec<&str> = above.filter_map(|id| Some(inv.folders.get(&id)?.info.name.as_str())).collect();
    names.reverse();
    if names.is_empty() {
        super::kinds::Kind::Inventory.name().to_owned()
    } else {
        names.join(" › ")
    }
}

/// The symbol of an item, as the inventory's type filters show it.
pub(super) fn icon(item: &InvItem, p: &crate::theme::Palette) -> &'static str {
    let glyph = crate::ui::inventory::category::filter_glyph(item.inv_type, p);
    glyph.map_or("file-text-filled", |(icon, _)| icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        crate::world::appearance::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        world
    }

    fn add(world: &mut World, id: u128, kind: i32, sub: u32) -> InvItem {
        let item = InvItem {
            id: Uuid::from_u128(id),
            parent: world.inventory.root,
            name: format!("item {id}"),
            asset_type: kind,
            flags: sub,
            ..Default::default()
        };
        world.inventory.items.insert(item.id, item.clone());
        item
    }

    fn acts(world: &World, worn: &[&InvItem], item: &InvItem) -> Acts {
        Wardrobe::wearing(world, worn.iter().map(|it| it.id).collect()).item(item)
    }

    #[test]
    fn clothing_is_added_and_what_is_worn_comes_off() {
        let mut world = demo();
        let (shirt, hat) = (add(&mut world, 9001, CLOTHING, 4), add(&mut world, 9002, OBJECT, 0));
        for item in [&shirt, &hat] {
            let acts_off = acts(&world, &[], item);
            assert_eq!(acts_off.enter.action, Action::Item(item.id, ItemDo::Add));
            assert_eq!(acts_off.again, None, "nothing is replaced");
            assert!(acts_off.more.iter().any(|deed| deed.action == Action::Item(item.id, ItemDo::Wear)));
            let acts_on = acts(&world, &[item], item);
            assert_eq!(acts_on.enter.action, Action::Item(item.id, ItemDo::TakeOff));
            assert!(acts_on.worn);
        }
    }

    #[test]
    fn a_body_part_asks_before_it_replaces_the_one_worn() {
        let mut world = demo();
        let (old, new, eyes) = (
            add(&mut world, 9001, BODY_PART, 1),
            add(&mut world, 9002, BODY_PART, 1),
            add(&mut world, 9003, BODY_PART, 3),
        );
        let other = acts(&world, &[&old, &eyes], &new);
        assert!(
            other.again.as_ref().is_some_and(|text| text.contains("item 9001")),
            "{:?}",
            other.again
        );
        let same = acts(&world, &[&old], &old);
        assert_eq!(same.enter.action, Action::Item(old.id, ItemDo::Show), "a body part never comes off");
        let physics = add(&mut world, 9004, CLOTHING, PHYSICS);
        assert_eq!(acts(&world, &[&old], &physics).again, None, "none is worn");
        let first = add(&mut world, 9005, CLOTHING, PHYSICS);
        assert!(acts(&world, &[&first], &physics).again.is_some());
    }

    /// The inventory's Add takes off a layer then, or is refused.
    #[test]
    fn with_every_layer_worn_one_more_asks_what_it_replaces() {
        let mut world = demo();
        let layers: Vec<InvItem> = (0..MAX_CLOTHING_LAYERS)
            .map(|n| add(&mut world, 9100 + n as u128, CLOTHING, if n == 0 { 4 } else { 5 }))
            .collect();
        let (shirt, socks) = (add(&mut world, 9001, CLOTHING, 4), add(&mut world, 9002, CLOTHING, 7));
        let hat = add(&mut world, 9003, OBJECT, 0);
        let worn: Vec<&InvItem> = layers.iter().collect();
        let one = acts(&world, &worn, &shirt);
        assert!(one.enter.enabled);
        assert!(one.again.is_some_and(|text| text.contains("item 9100")));
        assert!(!acts(&world, &worn, &socks).enter.enabled, "no layer of its type to replace");
        assert_eq!(acts(&world, &worn, &hat).again, None);
        assert_eq!(acts(&world, &worn[1..], &shirt).again, None, "room for one");
    }

    /// As in Firestorm, also where the locked one is under the one that goes.
    #[test]
    fn with_every_layer_worn_a_lock_on_any_of_its_type_greys_the_row() {
        let mut world = demo();
        let agent = Uuid::from_u128(1);
        crate::world::appearance::seed_demo_layers(&mut world.inventory, agent);
        let (lowest, top) = (Uuid::from_u128(714), Uuid::from_u128(725));
        let mut worn: HashSet<Uuid> = [lowest, Uuid::from_u128(724), top].into();
        worn.extend((0..MAX_CLOTHING_LAYERS).map(|n| add(&mut world, 9100 + n as u128, CLOTHING, 5).id));
        let tattoo = add(&mut world, 9001, CLOTHING, 14);
        let physics = add(&mut world, 9002, CLOTHING, PHYSICS);
        let root = world.inventory.root;
        for (id, parent, name) in [(9200, root, "#RLV"), (9201, Uuid::from_u128(9200), "Kept")] {
            let id = Uuid::from_u128(id);
            let mut folder = world.inventory.folders[&Uuid::from_u128(701)].clone();
            folder.info.id = id;
            folder.info.parent = parent;
            folder.info.name = name.to_owned();
            folder.info.type_default = -1;
            (folder.items, folder.children) = (Vec::new(), Vec::new());
            world.inventory.folders.insert(id, folder);
            if let Some(parent) = world.inventory.folders.get_mut(&parent) {
                parent.children.push(id);
            }
        }
        world.rlva_configure(true);
        world.rlva_console_input("@detachallthis:Kept=n");
        for kept in [None, Some(lowest), Some(top)] {
            for id in [lowest, top] {
                let parent = if Some(id) == kept { Uuid::from_u128(9201) } else { root };
                world.inventory.items.get_mut(&id).expect("a tattoo").parent = parent;
            }
            world.inventory.generation += 1;
            let wardrobe = Wardrobe::wearing(&world, worn.clone());
            for id in [lowest, top] {
                assert_eq!(wardrobe.locks.can_remove(id), Some(id) != kept, "{id}");
            }
            let acts = wardrobe.item(&tattoo);
            assert_eq!(acts.goes, Some(top));
            let free = kept.is_none();
            assert_eq!((acts.enter.enabled, acts.locked), (free, !free), "{kept:?}");
            assert!(wardrobe.item(&physics).enter.enabled, "it has a place of its own");
        }
    }

    #[test]
    fn a_lock_greys_the_row() {
        let mut world = demo();
        world.rlva_configure(true);
        let hat = add(&mut world, 9002, OBJECT, 0);
        assert!(acts(&world, &[], &hat).enter.enabled);
        world.rlva_console_input("@addattach=n");
        let locked = acts(&world, &[], &hat);
        assert!(locked.locked && !locked.enter.enabled);
    }
}
